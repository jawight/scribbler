use std::{io, path::Path};

pub(super) fn application_name(path: &Path) -> io::Result<String> {
    if path.is_absolute()
        && path
            .extension()
            .is_some_and(|extension| extension.eq_ignore_ascii_case("app"))
        && path.join("Contents/Info.plist").is_file()
        && let Some(name) = path.file_stem().and_then(|stem| stem.to_str())
    {
        return Ok(name.to_owned());
    }
    Err(io::Error::new(
        io::ErrorKind::NotFound,
        "Choose an available macOS application bundle.",
    ))
}

pub(super) fn invoke(application: Option<&str>) -> Option<String> {
    invoke_with(application, super::beep, launch_application)
}

fn invoke_with(
    application: Option<&str>,
    beep: impl FnOnce(),
    launch: impl FnOnce(&str) -> io::Result<()>,
) -> Option<String> {
    let Some(name) = application else {
        beep();
        return None;
    };

    launch(name).err().map(|error| launch_error(name, &error))
}

fn launch_error(name: &str, error: &io::Error) -> String {
    let mut message = format!(
        "Could not open the citation manager “{name}”. Check the selection in Preferences and verify that the application is installed."
    );
    if std::env::var_os("APP_SANDBOX_CONTAINER_ID").is_some() {
        message.push_str(" Open the citation manager manually before trying again.");
    }
    let details = error.to_string();
    if !details.is_empty() {
        message.push_str("\n\n");
        message.push_str(&details);
    }
    message
}

#[cfg(target_os = "macos")]
fn launch_application(name: &str) -> io::Result<()> {
    let output = std::process::Command::new("/usr/bin/open")
        .arg("-a")
        .arg(name)
        .output()?;
    if output.status.success() {
        return Ok(());
    }
    let details = String::from_utf8_lossy(&output.stderr);
    Err(io::Error::other(details.trim().to_owned()))
}

#[cfg(not(target_os = "macos"))]
fn launch_application(_: &str) -> io::Result<()> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "Citation manager launching is available on macOS.",
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn citation_command_without_a_manager_only_beeps() {
        let mut beeped = false;
        let problem = invoke_with(
            None,
            || beeped = true,
            |_| panic!("an unset manager must not launch an application"),
        );

        assert!(beeped);
        assert_eq!(problem, None);
    }

    #[test]
    fn citation_command_can_retry_the_same_name_after_failure() {
        let selection = Some(String::from("References"));
        let problem = invoke_with(
            selection.as_deref(),
            || panic!("a configured manager must not use the unset alert"),
            |name| {
                assert_eq!(name, "References");
                Err(io::Error::other("Application unavailable"))
            },
        )
        .unwrap();
        assert!(problem.contains("References"));
        assert!(problem.contains("Check the selection in Preferences"));
        assert!(problem.contains("verify that the application is installed"));
        assert!(problem.contains("Application unavailable"));

        let problem = invoke_with(
            selection.as_deref(),
            || panic!("a configured manager must not use the unset alert"),
            |name| {
                assert_eq!(name, "References");
                Ok(())
            },
        );
        assert_eq!(problem, None);
    }

    #[test]
    fn application_selection_stores_the_bundle_stem() {
        let root = std::env::temp_dir().join(format!("scribbler-citation-{}", uuid::Uuid::new_v4()));
        let bundle = root.join("References 2.0.APP");
        assert_eq!(
            application_name(&bundle).unwrap_err().kind(),
            io::ErrorKind::NotFound
        );

        std::fs::create_dir_all(bundle.join("Contents")).unwrap();
        std::fs::write(bundle.join("Contents/Info.plist"), "").unwrap();
        assert_eq!(application_name(&bundle).unwrap(), "References 2.0");
        std::fs::remove_dir_all(root).unwrap();
    }
}
