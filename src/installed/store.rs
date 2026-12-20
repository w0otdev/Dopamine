use super::{local_path, App, Source};
use crate::tweaks::{debloat, run_system, system_command, POWERSHELL};
use std::io;

// Match Start menu labels by package family, never by a translated display name.
// Framework, resource, OS and protected packages are not uninstall targets.
const LIST: &str = r#"
$ErrorActionPreference = 'Stop'
[Console]::OutputEncoding = [Text.UTF8Encoding]::new($false)
$labels = @{}
try {
    foreach ($item in Get-StartApps) {
        if ($item.AppID -like '*!*') {
            $family = $item.AppID.Split('!')[0]
            if (!$labels.ContainsKey($family)) { $labels[$family] = $item }
        }
    }
} catch {}
foreach ($app in Get-AppxPackage -PackageTypeFilter Main) {
    if ($app.IsFramework -or $app.NonRemovable -or $app.IsResourcePackage -or $app.SignatureKind -eq 'System') { continue }
    $entry = $labels[$app.PackageFamilyName]
    $label = $entry.Name -replace '[|\r\n]', ' '
    $publisher = ($app.Publisher -split ', ')[0] -replace '^CN=', '' -replace '[|\r\n]', ' '
    @($app.Name, $app.PackageFullName, $app.PackageFamilyName, $app.Version, $app.InstallLocation, $label, $publisher, $entry.AppID) -join '|'
}
"#;

const PRESENT: &str = r#"
$ErrorActionPreference = 'Stop'
[bool](Get-AppxPackage | Where-Object { $_.PackageFamilyName -ceq $env:DOPAMINE_FAMILY })
"#;

fn parse(line: &str) -> Option<App> {
    let mut fields = line.split('|');
    let name = fields.next()?;
    let package = debloat::App::from_package(name, fields.next()?)?;
    let family = fields.next()?;
    let publisher_id = family.strip_prefix(name)?.strip_prefix('_')?;
    if publisher_id.is_empty()
        || package.identity().rsplit_once('_')?.1 != publisher_id
        || !family
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b".-_".contains(&b))
    {
        return None;
    }
    let version = fields.next()?.to_owned();
    let folder = local_path(fields.next()?);
    let label = fields.next()?.trim();
    let publisher = fields.next()?.trim();
    let app_id = fields
        .next()
        .filter(|id| {
            id.split_once('!').is_some_and(|(prefix, key)| {
                prefix == family
                    && !key.is_empty()
                    && key
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b".-_".contains(&b))
            })
        })
        .map(str::to_owned);
    if fields.next().is_some() {
        return None;
    }
    Some(App {
        name: if label.is_empty() {
            package.label()
        } else {
            label
        }
        .to_owned(),
        publisher: if publisher.len() == 36 || publisher.is_empty() {
            "Microsoft Store"
        } else {
            publisher
        }
        .to_owned(),
        version,
        folder,
        icon: None,
        estimate: None,
        source: Source::Store {
            package,
            family: family.into(),
            app_id,
        },
    })
}

pub(super) fn list() -> io::Result<Vec<App>> {
    let output = run_system(system_command(POWERSHELL).args([
        "-NoLogo",
        "-NoProfile",
        "-NonInteractive",
        "-Command",
        LIST,
    ]))?;
    let mut apps: Vec<_> = output.lines().filter_map(parse).collect();
    apps.sort_unstable_by(|a, b| a.identity().cmp(b.identity()));
    apps.dedup_by(|a, b| a.identity() == b.identity());
    Ok(apps)
}

pub(super) fn present(family: &str) -> io::Result<bool> {
    let output = run_system(
        system_command(POWERSHELL)
            .args([
                "-NoLogo",
                "-NoProfile",
                "-NonInteractive",
                "-Command",
                PRESENT,
            ])
            .env("DOPAMINE_FAMILY", family),
    )?;
    match output.as_str() {
        "True" => Ok(true),
        "False" => Ok(false),
        _ => Err(io::Error::other(
            "Could not verify Microsoft Store package status.",
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn powershell_recovers_from_invalid_cwd_but_never_replays_a_started_command() {
        let mut probe = system_command(POWERSHELL);
        probe.args([
            "-NoLogo",
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            "if ([Environment]::CurrentDirectory -eq $PSHOME) { 'Mock.Studio' } else { exit 267 }",
        ]);
        // A normal start reaches exit 267. Replaying it from PowerShell's
        // directory would incorrectly turn the failure into success.
        assert!(run_system(&mut probe).is_err());
        // A file in place of a directory triggers ERROR_DIRECTORY at spawn.
        probe.current_dir(std::env::current_exe().unwrap());
        assert_eq!(run_system(&mut probe).unwrap(), "Mock.Studio");
    }

    #[test]
    fn store_rows_keep_versioned_identity_and_reject_different_families() {
        let line = r"Acme.Draw|Acme.Draw_1.2.0.0_x64__abc|Acme.Draw_abc|1.2.0.0|D:\WindowsApps\Acme.Draw_1.2.0.0_x64__abc|Vẽ hình|Acme";
        let app = parse(line).unwrap();
        assert_eq!(app.name, "Vẽ hình");
        assert_eq!(app.identity(), "Acme.Draw_1.2.0.0_x64__abc");
        assert!(parse(&line.replace("Draw_abc|", "Mail_abc|")).is_none());
        assert!(parse(&line.replace("Draw_abc|", "Draw_other|")).is_none());
        assert!(parse(&line.replace("Draw_1.", "Mail_1.")).is_none());
        assert!(parse(&line.replace("Draw_abc|", r"Draw_..\abc|")).is_none());
    }
}
