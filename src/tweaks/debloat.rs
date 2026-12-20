//! Optional, current-account app removal in More options.
//!
//! Package lists follow the default selections of Raphire/Win11Debloat (Appslist.txt)
//! and ChrisTitusTech/winutil, trimmed to promos, trials and dead apps. Store, Photos,
//! Paint, Calculator, Notepad, Terminal, Media Player, Xbox/gaming, Phone Link and
//! apps people commonly install themselves (Spotify, Netflix, WhatsApp…) are kept.

use super::system::{run, system_command, POWERSHELL};
use super::windows::ChangeGuard;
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

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct App {
    name: String,
    full_name: String,
}

impl App {
    pub(crate) fn from_package(name: &str, full_name: &str) -> Option<Self> {
        if name.is_empty() || full_name.contains(['|', '\0']) || !full_name.strip_prefix(name)?.starts_with('_') {
            return None;
        }
        Some(Self { name: name.into(), full_name: full_name.into() })
    }

    pub fn identity(&self) -> &str {
        &self.full_name
    }

    pub fn label(&self) -> &str {
        match self.name.as_str() {
            "Microsoft.549981C3F5F10" => "Cortana",
            "Microsoft.MicrosoftOfficeHub" => "Microsoft 365",
            "Microsoft.Office.OneNote" => "OneNote",
            "Microsoft.OutlookForWindows" => "Outlook",
            "MicrosoftTeams" => "Microsoft Teams (classic)",
            "MSTeams" => "Microsoft Teams",
            "Clipchamp.Clipchamp" => "Clipchamp",
            "Microsoft.3DBuilder" => "3D Builder",
            "Microsoft.Microsoft3DViewer" => "3D Viewer",
            "Microsoft.Getstarted" => "Tips",
            "Microsoft.MicrosoftJournal" => "Microsoft Journal",
            "Microsoft.MicrosoftPowerBIForWindows" => "Power BI",
            "Microsoft.MicrosoftSolitaireCollection" => "Microsoft Solitaire Collection",
            "Microsoft.MixedReality.Portal" => "Mixed Reality Portal",
            "Microsoft.NetworkSpeedTest" => "Network Speed Test",
            "Microsoft.OneConnect" => "Mobile Plans",
            "Microsoft.PowerAutomateDesktop" => "Power Automate",
            "Microsoft.Print3D" => "Print 3D",
            "Microsoft.SkypeApp" => "Skype",
            "Microsoft.WindowsFeedbackHub" => "Feedback Hub",
            "Microsoft.WindowsMaps" => "Maps",
            "MicrosoftCorporationII.MicrosoftFamily" => "Microsoft Family",
            "Microsoft.Office.Sway" => "Sway",
            "Microsoft.BingSearch" => "Bing Search",
            "Microsoft.BingWeather" => "Weather",
            "Microsoft.BingNews" => "News",
            "Microsoft.Todos" => "Microsoft To Do",
            "Microsoft.ZuneVideo" => "Movies & TV",
            "microsoft.windowscommunicationsapps" => "Mail and Calendar",
            name => name.strip_prefix("Microsoft.").unwrap_or(name),
        }
    }
}

// The catalog is a discovery filter only. Enumerate once, on demand, and keep
// the exact versioned package identities for the current Windows account.
const LIST: &str = r#"
$ErrorActionPreference = 'Stop'
$patterns = $env:DOPAMINE_APPS.Split('|')
foreach ($app in Get-AppxPackage) {
    if ($app.IsFramework -or $app.NonRemovable -or $app.IsResourcePackage) { continue }
    foreach ($pattern in $patterns) {
        if ($app.Name -like $pattern) {
            $app.Name + '|' + $app.PackageFullName
            break
        }
    }
}
"#;

pub fn installed() -> io::Result<Vec<App>> {
    let output = run(system_command(POWERSHELL)
        .args(["-NoLogo", "-NoProfile", "-NonInteractive", "-Command", LIST])
        .env("DOPAMINE_APPS", packages(false, false).join("|")))?;
    let mut apps: Vec<_> = output
        .lines()
        .filter_map(|line| {
            let (name, full_name) = line.trim().split_once('|')?;
            App::from_package(name, full_name)
        })
        .collect();
    apps.sort_by(|a, b| a.label().cmp(b.label()).then_with(|| a.full_name.cmp(&b.full_name)));
    apps.dedup_by(|a, b| a.full_name == b.full_name);
    Ok(apps)
}

const REMOVE: &str = r#"
$ErrorActionPreference = 'Stop'
$selected = $env:DOPAMINE_APPS.Split('|')
$removed = 0
foreach ($app in Get-AppxPackage) {
    if ($app.IsFramework -or $app.NonRemovable -or $app.IsResourcePackage) { continue }
    if ($selected -ccontains $app.PackageFullName) {
        try {
            Remove-AppxPackage -Package $app.PackageFullName -ErrorAction Stop
            $removed++
        } catch { continue }
    }
}
$removed
"#;

pub fn remove(apps: &[App]) -> io::Result<usize> {
    if apps.is_empty() {
        return Ok(0);
    }
    let _guard = ChangeGuard::acquire()?;
    let identities: Vec<_> = apps.iter().map(App::identity).collect();
    let output = run(system_command(POWERSHELL)
        .args(["-NoLogo", "-NoProfile", "-NonInteractive", "-Command", REMOVE])
        .env("DOPAMINE_APPS", identities.join("|")))?;
    let removed = output.trim().parse::<usize>()
        .map_err(|_| io::Error::other("Windows did not report the app removal result."))?;
    if removed != apps.len() {
        return Err(io::Error::other(format!(
            "Removed {removed} of {} apps. Some changed or were in use.", apps.len()
        )));
    }
    Ok(removed)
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
