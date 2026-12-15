//! Preinstalled app removal for Quick Dopamine.
//!
//! Package lists follow the default selections of Raphire/Win11Debloat (Appslist.txt)
//! and ChrisTitusTech/winutil, trimmed to promos, trials and dead apps. Store, Photos,
//! Paint, Calculator, Notepad, Terminal, Media Player, Xbox/gaming, Phone Link and
//! apps people commonly install themselves (Spotify, Netflix, WhatsApp…) are kept.

use super::system::{run, system_command};
use std::io;

pub const APPS: &[&str] = &[
    "Clipchamp.Clipchamp",
    "Microsoft.3DBuilder",
    "Microsoft.549981C3F5F10", // Cortana
    "Microsoft.Copilot",
    "Microsoft.Getstarted",
    "Microsoft.Messaging",
    "Microsoft.Microsoft3DViewer",
    "Microsoft.MicrosoftJournal",
    "Microsoft.MicrosoftPowerBIForWindows",
    "Microsoft.MicrosoftSolitaireCollection",
    "Microsoft.MixedReality.Portal",
    "Microsoft.NetworkSpeedTest",
    "Microsoft.OneConnect",
    "Microsoft.People",
    "Microsoft.PowerAutomateDesktop",
    "Microsoft.Print3D",
    "Microsoft.SkypeApp",
    "Microsoft.Todos",
    "Microsoft.Wallet",
    "Microsoft.WindowsFeedbackHub",
    "Microsoft.WindowsMaps",
    "Microsoft.ZuneVideo",
    "microsoft.windowscommunicationsapps", // retired Mail and Calendar
    "MicrosoftCorporationII.MicrosoftFamily",
    "*ACGMediaPlayer*",
    "*ActiproSoftwareLLC*",
    "*AdobePhotoshopExpress*",
    "*Amazon.com.Amazon*",
    "*Asphalt8Airborne*",
    "*AutodeskSketchBook*",
    "*BubbleWitch3Saga*",
    "*CaesarsSlotsFreeCasino*",
    "*CandyCrush*",
    "*COOKINGFEVER*",
    "*CyberLinkMediaSuiteEssentials*",
    "*DisneyMagicKingdoms*",
    "*DrawboardPDF*",
    "*EclipseManager*",
    "*FarmVille2CountryEscape*",
    "*Flipboard*",
    "*HiddenCity*",
    "*iHeartRadio*",
    "*MarchofEmpires*",
    "*NYTCrossword*",
    "*PhototasticCollage*",
    "*PicsArt-PhotoStudio*",
    "*PolarrPhotoEditorAcademicEdition*",
    "*RoyalRevolt*",
    "*Sidia.LiveWallpaper*",
    "*SlingTV*",
    "*TuneInRadio*",
    "*Wunderlist*",
    "*XING*",
];

pub const BING: &[&str] = &[
    "Microsoft.BingFinance",
    "Microsoft.BingFoodAndDrink",
    "Microsoft.BingHealthAndFitness",
    "Microsoft.BingNews",
    "Microsoft.BingSearch",
    "Microsoft.BingSports",
    "Microsoft.BingTranslator",
    "Microsoft.BingTravel",
    "Microsoft.BingWeather",
    "Microsoft.News",
];

pub const OFFICE: &[&str] = &[
    "Microsoft.MicrosoftOfficeHub",
    "Microsoft.Office.OneNote",
    "Microsoft.Office.Sway",
    "Microsoft.OutlookForWindows",
    "MicrosoftTeams",
    "MSTeams",
];

pub fn packages(keep_bing: bool, keep_office: bool) -> Vec<&'static str> {
    let mut list = APPS.to_vec();
    if !keep_bing {
        list.extend(BING);
    }
    if !keep_office {
        list.extend(OFFICE);
    }
    list
}

const SCRIPT: &str = r#"
$ErrorActionPreference = 'SilentlyContinue'
$removed = 0
foreach ($name in $env:DOPAMINE_APPS.Split('|')) {
    foreach ($package in Get-AppxPackage -AllUsers -Name $name) {
        Remove-AppxPackage -Package $package.PackageFullName -AllUsers
        if ($?) { $removed++ }
    }
    Get-AppxProvisionedPackage -Online |
        Where-Object { $_.DisplayName -like $name } |
        Remove-AppxProvisionedPackage -Online | Out-Null
}
$removed
"#;

/// Removes the packages for every user and from the provisioning image so new
/// accounts do not get them back. Returns how many installed packages were removed.
pub fn remove(packages: &[&str]) -> io::Result<usize> {
    if packages.is_empty() {
        return Ok(0);
    }
    let output = run(system_command(r"WindowsPowerShell\v1.0\powershell.exe")
        .args(["-NoLogo", "-NoProfile", "-NonInteractive", "-Command", SCRIPT])
        .env("DOPAMINE_APPS", packages.join("|")))?;
    Ok(output.lines().last().and_then(|n| n.trim().parse().ok()).unwrap_or(0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opt_in_lists_only_join_when_not_kept() {
        let keep = packages(true, true);
        assert!(BING.iter().chain(OFFICE).all(|p| !keep.contains(p)));
        let all = packages(false, false);
        assert!(BING.iter().chain(OFFICE).all(|p| all.contains(p)));
        // Names travel as one '|' separated env var.
        assert!(all.iter().all(|p| !p.contains('|')));
    }
}
