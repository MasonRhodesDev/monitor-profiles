use std::ffi::OsString;
use std::fmt;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Component, Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::model::Profile;
use crate::parse::from_toml;

const USER_PROFILES_SUBDIR: &str = "hypr/profiles";

#[derive(Debug)]
#[non_exhaustive]
pub enum SaveError {
    InvalidName(String),
    InvalidProfile(String),
    Io { path: PathBuf, source: io::Error },
}

impl fmt::Display for SaveError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SaveError::InvalidName(msg) => write!(f, "invalid profile name: {msg}"),
            SaveError::InvalidProfile(msg) => write!(f, "refusing to save invalid profile: {msg}"),
            SaveError::Io { path, source } => write!(f, "{}: {source}", path.display()),
        }
    }
}

impl std::error::Error for SaveError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            SaveError::Io { source, .. } => Some(source),
            _ => None,
        }
    }
}

pub fn user_profiles_dir() -> Option<PathBuf> {
    user_profiles_dir_from(
        std::env::var_os("XDG_CONFIG_HOME"),
        std::env::var_os("HOME"),
    )
}

fn user_profiles_dir_from(
    xdg_config_home: Option<OsString>,
    home: Option<OsString>,
) -> Option<PathBuf> {
    let absolute = |v: OsString| Some(PathBuf::from(v)).filter(|p| p.is_absolute());
    xdg_config_home
        .and_then(absolute)
        .or_else(|| home.and_then(absolute).map(|h| h.join(".config")))
        .map(|config| config.join(USER_PROFILES_SUBDIR))
}

pub fn validate_profile_name(name: &str) -> Result<(), SaveError> {
    let invalid = |why: &str| Err(SaveError::InvalidName(format!("{name:?} {why}")));
    if name.is_empty() {
        return invalid("is empty");
    }
    if name.starts_with('.') {
        return invalid("starts with '.', which loaders skip");
    }
    if name.contains(['/', '\\', '\0']) {
        return invalid("contains a path separator or NUL");
    }
    let mut components = Path::new(name).components();
    match (components.next(), components.next()) {
        (Some(Component::Normal(_)), None) => Ok(()),
        _ => invalid("is not a single file name"),
    }
}

pub fn validate_profile_toml(name: &str, text: &str) -> Result<Profile, SaveError> {
    let (profile, warnings) = from_toml(name, text).map_err(SaveError::InvalidProfile)?;
    if !warnings.is_empty() {
        return Err(SaveError::InvalidProfile(warnings.join("; ")));
    }
    if profile.monitors.is_empty() {
        return Err(SaveError::InvalidProfile("profile has no monitors".into()));
    }
    Ok(profile)
}

pub fn save_profile_toml(dir: &Path, name: &str, text: &str) -> Result<PathBuf, SaveError> {
    validate_profile_name(name)?;
    let expected = validate_profile_toml(name, text)?;
    let io_err = |path: &Path| {
        let path = path.to_path_buf();
        move |source| SaveError::Io { path, source }
    };

    fs::create_dir_all(dir).map_err(io_err(dir))?;
    let target = dir.join(format!("{name}.toml"));
    check_target(&target)?;
    let temp = temp_path(dir, name);

    let result = write_and_verify(&temp, &target, name, text, &expected)
        .and_then(|()| fs::rename(&temp, &target).map_err(io_err(&target)));
    if result.is_err() {
        let _ = fs::remove_file(&temp);
    }
    result?;
    if let Ok(d) = File::open(dir) {
        let _ = d.sync_all();
    }
    Ok(target)
}

fn check_target(path: &Path) -> Result<(), SaveError> {
    let refuse = |why: String| {
        Err(SaveError::Io {
            path: path.to_path_buf(),
            source: io::Error::other(why),
        })
    };
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.file_type().is_symlink() => {
            let dest = fs::read_link(path)
                .map(|d| d.display().to_string())
                .unwrap_or_else(|_| "an unreadable target".into());
            refuse(format!(
                "is a symlink to {dest}; refusing to write through it"
            ))
        }
        Ok(meta) if !meta.is_file() => refuse("exists and is not a regular file".into()),
        _ => Ok(()),
    }
}

fn temp_path(dir: &Path, name: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or_default();
    dir.join(format!(".{name}.toml.{}.{nanos}.tmp", std::process::id()))
}

fn write_and_verify(
    temp: &Path,
    target: &Path,
    name: &str,
    text: &str,
    expected: &Profile,
) -> Result<(), SaveError> {
    let io_err = |source| SaveError::Io {
        path: temp.to_path_buf(),
        source,
    };
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(temp)
        .map_err(io_err)?;
    if let Ok(meta) = fs::metadata(target) {
        file.set_permissions(meta.permissions()).map_err(io_err)?;
    }
    file.write_all(text.as_bytes()).map_err(io_err)?;
    file.sync_all().map_err(io_err)?;
    drop(file);

    let written = fs::read_to_string(temp).map_err(io_err)?;
    let reparsed = validate_profile_toml(name, &written)?;
    if &reparsed != expected {
        return Err(SaveError::InvalidProfile(
            "written file does not parse back to the same profile".into(),
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parse::load_dir;

    const VALID: &str = "match = [\"desc:Test Panel\"]\n\n[[monitor]]\noutput = \"DP-1\"\nmode = \"1920x1080@60\"\n";

    struct TempDir(PathBuf);
    impl TempDir {
        fn new(tag: &str) -> Self {
            let nanos = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos();
            let p = std::env::temp_dir().join(format!(
                "monitor-profiles-store-{tag}-{}-{nanos}",
                std::process::id()
            ));
            fs::create_dir_all(&p).unwrap();
            TempDir(p)
        }
    }
    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn entries(dir: &Path) -> Vec<String> {
        let mut v: Vec<String> = fs::read_dir(dir)
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        v.sort();
        v
    }

    #[test]
    fn saves_into_missing_dir_and_loads_back() {
        let tmp = TempDir::new("new");
        let dir = tmp.0.join("hypr/profiles");
        let path = save_profile_toml(&dir, "desk", VALID).unwrap();
        assert_eq!(path, dir.join("desk.toml"));
        assert_eq!(fs::read_to_string(&path).unwrap(), VALID);
        let (profiles, diags) = load_dir(&dir);
        assert!(diags.is_empty());
        assert_eq!(profiles.len(), 1);
        assert_eq!(profiles[0].name, "desk");
        assert_eq!(entries(&dir), vec!["desk.toml"]);
    }

    #[test]
    fn overwrites_valid_existing_file() {
        let tmp = TempDir::new("over");
        save_profile_toml(&tmp.0, "desk", VALID).unwrap();
        let updated = VALID.replace("1920x1080@60", "2560x1440@144");
        save_profile_toml(&tmp.0, "desk", &updated).unwrap();
        assert_eq!(
            fs::read_to_string(tmp.0.join("desk.toml")).unwrap(),
            updated
        );
        assert_eq!(entries(&tmp.0), vec!["desk.toml"]);
    }

    #[test]
    fn invalid_content_never_clobbers_existing_file() {
        let tmp = TempDir::new("bad");
        save_profile_toml(&tmp.0, "desk", VALID).unwrap();
        for bad in [
            "not toml [",
            "match = []\n",
            "match = [\"x\"]\n",
            "match = [\"x\"]\nbogus = 1\n",
            "match = [\"x\"]\n[[monitor]]\noutput = \"DP-1\"\nscale = -1.0\n",
        ] {
            let err = save_profile_toml(&tmp.0, "desk", bad).unwrap_err();
            assert!(
                matches!(err, SaveError::InvalidProfile(_)),
                "{bad:?}: {err}"
            );
        }
        assert_eq!(fs::read_to_string(tmp.0.join("desk.toml")).unwrap(), VALID);
        assert_eq!(entries(&tmp.0), vec!["desk.toml"]);
    }

    #[test]
    fn rejects_names_that_escape_or_hide() {
        let tmp = TempDir::new("names");
        for name in ["", ".hidden", "../evil", "a/b", "..", "a\\b", "x\0y"] {
            let err = save_profile_toml(&tmp.0, name, VALID).unwrap_err();
            assert!(matches!(err, SaveError::InvalidName(_)), "{name:?}: {err}");
        }
        assert!(entries(&tmp.0).is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn refuses_symlinked_target_and_keeps_mode() {
        use std::os::unix::fs::{PermissionsExt, symlink};
        let tmp = TempDir::new("link");
        let elsewhere = tmp.0.join("elsewhere");
        let dir = tmp.0.join("profiles");
        fs::create_dir_all(&elsewhere).unwrap();
        fs::create_dir_all(&dir).unwrap();
        let real = elsewhere.join("desk.toml");
        fs::write(&real, VALID).unwrap();
        symlink(&real, dir.join("desk.toml")).unwrap();
        let updated = VALID.replace("1920x1080@60", "3840x2160@60");
        let err = save_profile_toml(&dir, "desk", &updated).unwrap_err();
        assert!(err.to_string().contains("symlink"), "{err}");
        assert_eq!(fs::read_to_string(&real).unwrap(), VALID);
        assert_eq!(entries(&dir), vec!["desk.toml"]);

        let plain = dir.join("lap.toml");
        fs::write(&plain, VALID).unwrap();
        fs::set_permissions(&plain, fs::Permissions::from_mode(0o640)).unwrap();
        save_profile_toml(&dir, "lap", &updated).unwrap();
        assert_eq!(fs::read_to_string(&plain).unwrap(), updated);
        assert_eq!(
            fs::metadata(&plain).unwrap().permissions().mode() & 0o777,
            0o640
        );
    }

    #[test]
    fn serializer_output_round_trips_through_save() {
        let tmp = TempDir::new("roundtrip");
        let (profile, _) = from_toml(
            "desk",
            "description = \"d\"\nmatch = [\"desc:A\", \"desc:B\"]\nedp = \"disable\"\ngpu = \"dgpu\"\nhooks = [\"h\"]\npriority = 9\n[[monitor]]\noutput = \"desc:A\"\nmode = \"3840x2160@120\"\nscale = 1.5\nposition = [0, 0]\ntransform = 1\n[[monitor]]\noutput = \"eDP-1\"\nenabled = false\n[[workspace]]\nworkspace = \"1\"\nmonitor = \"desc:A\"\ndefault = true\n",
        )
        .unwrap();
        save_profile_toml(&tmp.0, "desk", &crate::serialize::to_toml(&profile)).unwrap();
        let (loaded, diags) = load_dir(&tmp.0);
        assert!(diags.is_empty());
        assert_eq!(loaded, vec![profile]);
    }

    #[test]
    fn refuses_to_replace_a_directory() {
        let tmp = TempDir::new("dir");
        fs::create_dir_all(tmp.0.join("desk.toml")).unwrap();
        let err = save_profile_toml(&tmp.0, "desk", VALID).unwrap_err();
        assert!(matches!(err, SaveError::Io { .. }), "{err}");
    }

    #[test]
    fn user_dir_prefers_absolute_xdg_and_fails_closed() {
        let some = |s: &str| Some(OsString::from(s));
        assert_eq!(
            user_profiles_dir_from(some("/x/cfg"), some("/home/u")),
            Some(PathBuf::from("/x/cfg/hypr/profiles"))
        );
        assert_eq!(
            user_profiles_dir_from(None, some("/home/u")),
            Some(PathBuf::from("/home/u/.config/hypr/profiles"))
        );
        assert_eq!(
            user_profiles_dir_from(some("relative"), some("/home/u")),
            Some(PathBuf::from("/home/u/.config/hypr/profiles"))
        );
        assert_eq!(user_profiles_dir_from(some(""), None), None);
        assert_eq!(user_profiles_dir_from(None, some("rel")), None);
        assert_eq!(user_profiles_dir_from(None, None), None);
    }
}
