use super::registry::Scope;
use super::{files, leftovers, local_path, registered, store, App, Leftover, Source};
use crate::tweaks::{debloat, ChangeGuard};
use std::{io, path::Path, thread, time::Duration};

mod process;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Launch {
    Msi(String),
    Vendor { exe: String, args: String },
}

fn product_code(key: &str) -> bool {
    key.len() == 38
        && key.bytes().enumerate().all(|(i, b)| match i {
            0 => b == b'{',
            37 => b == b'}',
            9 | 14 | 19 | 24 => b == b'-',
            _ => b.is_ascii_hexdigit(),
        })
}

fn split_command(command: &str) -> Option<(&str, &str)> {
    let command = command.trim();
    if command.contains(['\r', '\n', '\0']) {
        return None;
    }
    if let Some(quoted) = command.strip_prefix('"') {
        let (exe, tail) = quoted.split_once('"')?;
        if !tail.is_empty() && !tail.starts_with(char::is_whitespace) {
            return None;
        }
        return Some((exe, tail.trim_start()));
    }
    let lower = command.to_ascii_lowercase();
    if lower.starts_with("msiexec ") {
        return Some(("msiexec", command[7..].trim_start()));
    }
    let end = lower.find(".exe")? + 4;
    let (exe, tail) = command.split_at(end);
    if !tail.is_empty() && !tail.starts_with(char::is_whitespace) {
        return None;
    }
    Some((exe, tail.trim_start()))
}

impl Launch {
    pub(super) fn parse(key: &str, raw: &str, windows_installer: bool) -> Option<Self> {
        // Reconstruct MSI removal from the registered product code only. An
        // /I (maintenance) entry is common. Do not replay properties or UI flags.
        if windows_installer && raw.is_empty() {
            return product_code(key).then(|| Self::Msi(key.into()));
        }
        let (image, args) = split_command(raw)?;
        let name = Path::new(image).file_name()?.to_str()?.to_ascii_lowercase();
        if matches!(name.as_str(), "msiexec" | "msiexec.exe") {
            if !product_code(key) {
                return None;
            }
            let lower = args.to_ascii_lowercase();
            let rest = ["/uninstall", "/i", "/x", "-i", "-x"]
                .into_iter()
                .find_map(|flag| lower.strip_prefix(flag))?
                .trim_start();
            let id = rest.split_whitespace().next()?.trim_matches('"');
            return id.eq_ignore_ascii_case(key).then(|| Self::Msi(key.into()));
        }
        if windows_installer {
            return None;
        }

        // Only explicit local vendor executables. Never pass registry text to a
        // shell, launch an interpreter, or search PATH for an unquoted image.
        let exe = local_path(image)?;
        let stem = name.strip_suffix(".exe")?;
        let uninstall_name = stem.contains("uninstall")
            || stem.starts_with("unins")
            || matches!(stem, "unwise" | "uninst" | "remove" | "uninstaller");
        let flag = args.split_whitespace().any(|arg| {
            matches!(
                arg.trim_matches('"').to_ascii_lowercase().as_str(),
                "/uninstall"
                    | "-uninstall"
                    | "--uninstall"
                    | "/remove"
                    | "-remove"
                    | "--remove"
                    | "uninstall"
                    | "-uninst"
                    | "/uninst"
                    | "/uninstalluserinstalls"
            )
        });
        let steam = stem == "steam"
            && args
                .strip_prefix("steam://uninstall/")
                .is_some_and(|id| !id.is_empty() && id.bytes().all(|b| b.is_ascii_digit()));
        if !uninstall_name && !flag && !steam {
            return None;
        }
        if matches!(
            stem,
            "cmd"
                | "powershell"
                | "powershell_ise"
                | "pwsh"
                | "wscript"
                | "cscript"
                | "mshta"
                | "rundll32"
                | "regsvr32"
                | "reg"
                | "explorer"
                | "conhost"
                | "wmic"
                | "wsl"
                | "bash"
                | "python"
                | "pythonw"
                | "node"
                | "java"
                | "javaw"
                | "dotnet"
                | "schtasks"
                | "taskkill"
                | "control"
                | "installutil"
                | "msbuild"
                | "dopamine"
        ) {
            return None;
        }
        Some(Self::Vendor {
            exe: exe.to_str()?.into(),
            args: args.to_owned(),
        })
    }

    pub(super) fn executable(&self) -> Option<&Path> {
        match self {
            Self::Msi(_) => None,
            Self::Vendor { exe, .. } => Some(Path::new(exe)),
        }
    }

    fn should_run_elevated(&self, scope: Scope) -> bool {
        match self {
            Self::Msi(_) => true,
            Self::Vendor { exe, .. } => {
                scope != Scope::User || crate::scanner::is_path_admin_protected(Path::new(exe))
            }
        }
    }

    fn run(&self, scope: Scope) -> io::Result<u32> {
        let system = crate::tweaks::system_dir();
        let elevated = self.should_run_elevated(scope);
        match self {
            Self::Msi(code) => {
                let msi = system.join("msiexec.exe");
                let args = format!("/x {code} /norestart");
                if elevated {
                    process::launch_elevated(&msi, &args)
                } else {
                    process::launch(&msi, &args)
                }
            }
            Self::Vendor { exe, args } => {
                let path = Path::new(exe);
                if !files::regular_local(path, false) || super::within(path, system) {
                    return Err(io::Error::other(
                        "The registered uninstaller is missing or unsafe to open.",
                    ));
                }
                if elevated {
                    process::launch_elevated(path, args)
                } else {
                    process::launch(path, args)
                }
            }
        }
    }
}

pub(crate) struct Outcome {
    pub leftovers: Vec<Leftover>,
    pub message: String,
}

fn verified_exit(
    code: u32,
    mut registered: impl FnMut() -> io::Result<bool>,
    mut wait: impl FnMut(),
) -> io::Result<bool> {
    match code {
        0 => {}
        1641 | 3010 => return Ok(false),
        1223 | 1602 => return Err(io::Error::other("Uninstall canceled.")),
        _ => {
            return Err(io::Error::other(format!(
                "Uninstaller exited with code {code}."
            )))
        }
    }
    for attempt in 0..=32 {
        if !registered()? {
            return Ok(true);
        }
        if attempt < 32 {
            wait();
        }
    }
    Err(io::Error::other(
        "Windows still lists this app. Finish the uninstaller and refresh.",
    ))
}

fn check_registration(expected: &App, current: Option<&App>) -> io::Result<()> {
    if !expected.can_remove() || current != Some(expected) {
        return Err(io::Error::other(
            "This installation changed. Refresh Apps and try again.",
        ));
    }
    Ok(())
}

pub(crate) fn uninstall(app: &App) -> io::Result<Outcome> {
    match &app.source {
        Source::Desktop {
            scope, key, launch, ..
        } => {
            let _guard = ChangeGuard::acquire()?;
            let current =
                registered(*scope, key)?.and_then(|record| App::desktop(*scope, key, &record));
            check_registration(app, current.as_ref())?;
            let launch = launch
                .as_ref()
                .ok_or_else(|| io::Error::other("Unsupported uninstaller."))?;
            let code = launch.run(*scope)?;
            if !verified_exit(
                code,
                || Ok(registered(*scope, key)?.is_some()),
                || thread::sleep(Duration::from_millis(250)),
            )? {
                return Ok(Outcome {
                    leftovers: Vec::new(),
                    message: "Windows needs a restart to finish uninstalling.".into(),
                });
            }
        }
        Source::Store {
            package, family, ..
        } => {
            // The shared remover re-enumerates exact, versioned package identities
            // under its change guard before it calls Remove-AppxPackage.
            debloat::remove(std::slice::from_ref(package))?;
            if store::present(family)? {
                return Err(io::Error::other(
                    "Windows still lists this package. Refresh Apps.",
                ));
            }
        }
    }

    match leftovers::find(app) {
        Ok(items) => Ok(Outcome {
            leftovers: items,
            message: format!("Uninstalled {}.", app.name),
        }),
        Err(e) => Ok(Outcome {
            leftovers: Vec::new(),
            message: format!("Uninstalled. Review unavailable · {e}"),
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::installed::fixture;
    const ID: &str = "{A1234567-89AB-4CDE-8FAB-123456789ABC}";

    #[test]
    fn msi_requires_an_exact_product_and_never_replays_extra_arguments() {
        for raw in [
            format!("MsiExec.exe /I{ID}"),
            format!(r#""C:\Windows\System32\msiexec.exe" /x "{ID}" /qn"#),
            format!("msiexec /X {ID}"),
            String::new(),
        ] {
            assert_eq!(Launch::parse(ID, &raw, true), Some(Launch::Msi(ID.into())));
        }
        assert!(
            Launch::parse(ID, &format!("msiexec.exe /x{}", ID.replace('8', "4")), true).is_none()
        );
        assert!(Launch::parse("{other}", "msiexec.exe /x{other}", true).is_none());
        assert!(Launch::parse(ID, "powershell.exe -Command anything", true).is_none());
    }

    #[test]
    fn only_vendor_programs_and_recognized_removals_are_accepted() {
        for raw in [
            r#""D:\App One\Uninstall.exe" /user"#,
            r"D:\App One\unins000.exe",
            r#""D:\App One\Update.exe" --uninstall"#,
            r"D:\Steam\steam.exe steam://uninstall/123",
        ] {
            assert!(Launch::parse("app", raw, false).is_some(), "{raw}");
        }
        for raw in [
            r#"uninstall.exe"#,
            r#"D:\cmd.exe /c remove --uninstall"#,
            r#"D:\setup.exe --install"#,
            r"C:\Windows\powershell.exe -Command uninstall",
            r"\\server\share\Uninstall.exe",
            r"C:\Apps\..\user\Uninstall.exe",
            r"C:\App\Uninstall.exe.bat",
            r#""D:\Uninstall.exe"bad"#,
            "D:\\App\\uninstall.exe\nextra",
            r"C:\Steam\steam.exe steam://uninstall/12&more",
        ] {
            assert!(Launch::parse("app", raw, false).is_none(), "{raw}");
        }
    }

    #[test]
    fn changes_after_confirmation_block_launch() {
        let app = fixture("Mock Studio", r"D:\Apps\Mock Studio", None);
        let mut changed = app.clone();
        assert!(check_registration(&app, None).is_err());
        assert!(check_registration(&app, Some(&app)).is_ok());
        changed.version = "2".into();
        assert!(check_registration(&app, Some(&changed)).is_err());
        changed = app.clone();
        if let Source::Desktop { command, .. } = &mut changed.source {
            *command = "other".into();
        }
        assert!(check_registration(&app, Some(&changed)).is_err());
    }

    #[test]
    fn only_confirmed_disappearance_allows_review() {
        for code in [1, 267, 1223, 1602, 1603] {
            assert!(verified_exit(code, || panic!(), || panic!()).is_err());
        }
        assert!(!verified_exit(3010, || panic!(), || panic!()).unwrap());
        assert!(verified_exit(0, || Ok(true), || ()).is_err());
        assert!(verified_exit(0, || Err(io::Error::other("denied")), || ()).is_err());
        let mut responses = [true, true, false].into_iter();
        assert!(verified_exit(0, || Ok(responses.next().unwrap()), || ()).unwrap());
    }

    #[test]
    fn machine_msi_and_program_files_uninstallers_keep_admin_token() {
        let msi = Launch::Msi(ID.into());
        assert!(msi.should_run_elevated(Scope::User));
        assert!(msi.should_run_elevated(Scope::Machine64));

        let pf = Launch::Vendor {
            exe: r"C:\Program Files\Acme\unins000.exe".into(),
            args: String::new(),
        };
        assert!(pf.should_run_elevated(Scope::Machine64));
        assert!(pf.should_run_elevated(Scope::Machine32));
        assert!(pf.should_run_elevated(Scope::User));

        let user_app = Launch::Vendor {
            exe: r"C:\Users\alice\AppData\Local\Acme\Uninstall.exe".into(),
            args: String::new(),
        };
        assert!(user_app.should_run_elevated(Scope::Machine64));
        assert!(user_app.should_run_elevated(Scope::Machine32));
        assert!(!user_app.should_run_elevated(Scope::User));
    }
}
