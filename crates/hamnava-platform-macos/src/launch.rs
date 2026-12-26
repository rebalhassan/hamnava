//! Launches installed apps.
use std::process::{Command, Stdio};

use async_trait::async_trait;
use hamnava_platform::{valid_app_id, AppLauncher, PlatformError};

/// Launches apps with `/usr/bin/open`.
#[derive(Debug, Default)]
pub struct MacAppLauncher;

/// Arguments for `open`: `-b` for a bundle id, `-a` for an app name, `None`
/// for anything that is not a plain name.
fn open_args(app_id: &str) -> Option<[String; 2]> {
    if !valid_app_id(app_id) || app_id.starts_with('-') {
        return None;
    }
    let bundle_id = app_id.contains('.')
        && !app_id.contains(' ')
        && !app_id.to_ascii_lowercase().ends_with(".app");
    Some([if bundle_id { "-b" } else { "-a" }.into(), app_id.into()])
}

/// Whether `open` found and started the app. Its messages are dropped.
fn open(args: &[String; 2]) -> Result<bool, PlatformError> {
    Ok(Command::new("/usr/bin/open")
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()?
        .success())
}

#[async_trait]
impl AppLauncher for MacAppLauncher {
    async fn launch(&self, app_id: &str) -> Result<(), PlatformError> {
        let args = open_args(app_id)
            .ok_or_else(|| PlatformError::Unavailable("invalid application identifier".into()))?;
        let launched = tokio::task::spawn_blocking(move || {
            // Some names look like a bundle id: Zoom's app is called "zoom.us".
            let [flag, name] = &args;
            Ok::<_, PlatformError>(
                open(&args)? || (flag == "-b" && open(&["-a".into(), name.clone()])?),
            )
        })
        .await
        .map_err(|_| PlatformError::Unavailable("app launch worker failed".into()))??;
        if launched {
            Ok(())
        } else {
            Err(PlatformError::Unavailable(
                "macOS couldn't find or launch that app".into(),
            ))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn launch_arguments_never_reach_a_shell() {
        let args = |flag: &str, name: &str| Some([flag.to_owned(), name.to_owned()]);
        assert_eq!(
            open_args("com.apple.Safari"),
            args("-b", "com.apple.Safari")
        );
        assert_eq!(
            open_args("Visual Studio Code"),
            args("-a", "Visual Studio Code")
        );
        assert_eq!(open_args("Safari.app"), args("-a", "Safari.app"));
        for bad in ["../Calculator", "-n", "", "/bin/sh", "a;b"] {
            assert_eq!(open_args(bad), None, "{bad}");
        }
    }

    #[tokio::test]
    async fn a_refused_name_is_an_error_value() {
        assert!(MacAppLauncher.launch("-n").await.is_err());
    }

    #[tokio::test]
    #[ignore = "live: opens Calculator"]
    async fn live_opens_calculator_and_reports_an_unknown_app() {
        MacAppLauncher.launch("com.apple.calculator").await.unwrap();
        let error = MacAppLauncher.launch("No Such App 7f3a").await.unwrap_err();
        assert!(error.to_string().contains("couldn't find or launch"));
    }
}
