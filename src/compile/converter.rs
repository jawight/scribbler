use std::{
    env, fs, io,
    path::{Path, PathBuf},
};

pub(super) fn discover(program: &str) -> Option<PathBuf> {
    let search_path = env::var_os("PATH").unwrap_or_default();
    let locations = env::split_paths(&search_path);
    #[cfg(target_os = "macos")]
    let locations = locations.chain(
        [
            "/opt/homebrew/bin",
            "/usr/local/bin",
            "/opt/local/bin",
            "/Library/TeX/texbin",
            "/usr/texbin",
        ]
        .into_iter()
        .map(PathBuf::from),
    );
    let executable = if cfg!(windows) {
        format!("{program}.exe")
    } else {
        program.to_owned()
    };
    locations
        .filter(|directory| directory.is_absolute())
        .map(|directory| directory.join(&executable))
        .find(|path| is_executable(path))
}

pub(super) fn is_executable(path: &Path) -> bool {
    let Ok(metadata) = fs::metadata(path) else {
        return false;
    };
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        if metadata.permissions().mode() & 0o111 == 0 {
            return false;
        }
    }
    metadata.is_file()
}

pub(super) struct Staging(pub(super) PathBuf, bool);

impl Staging {
    pub(super) fn create(parent: &Path, label: &str) -> io::Result<Self> {
        let path = parent.join(format!(".scribbler-{label}-{}", uuid::Uuid::new_v4()));
        let mut directory = fs::DirBuilder::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt as _;
            directory.mode(0o700);
        }
        directory.create(&path).map_err(|error| {
            io::Error::new(
                error.kind(),
                format!("Could not create the {label} staging directory: {error}"),
            )
        })?;
        Ok(Self(path, false))
    }
    pub(super) fn retain(&mut self) {
        self.1 = true;
    }
}

impl Drop for Staging {
    fn drop(&mut self) {
        if !self.1 {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
}
