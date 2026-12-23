#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LaunchOptions {
    pub deep_mode: bool,
    pub drive: Option<String>,
    pub auto_clear: Option<String>,
    pub tweaks: Option<String>,
}

impl LaunchOptions {
    pub fn elevation_args(&self) -> String {
        // Rebuild only recognized options. Drive roots are passed as C: without a trailing slash.
        let mut params = String::from("--elevation-requested");
        if self.deep_mode {
            params.push_str(" --deep");
        }
        if let Some(drive) = &self.drive {
            params.push_str(" --drive ");
            params.push_str(drive.trim_end_matches('\\'));
        }
        if let Some(scope) = &self.auto_clear {
            params.push_str(" --clear ");
            params.push_str(scope);
        }
        if let Some(choices) = &self.tweaks {
            params.push_str(" --tweaks=");
            params.push_str(choices);
        }
        params
    }
}

pub fn parse_launch_args(args: &[String]) -> LaunchOptions {
    let mut opts = LaunchOptions::default();
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--deep" => opts.deep_mode = true,
            "--drive" => {
                if let Some(val) = args.get(i + 1) {
                    let trimmed = val.trim();
                    if trimmed.as_bytes().get(1) == Some(&b':')
                        && trimmed.as_bytes()[0].is_ascii_alphabetic()
                    {
                        opts.drive = Some(format!("{}:\\", &trimmed[0..1].to_ascii_uppercase()));
                    }
                    i += 1;
                }
            }
            "--clear" => {
                if let Some(val) = args.get(i + 1) {
                    let lower = val.trim().to_ascii_lowercase();
                    if matches!(
                        lower.as_str(),
                        "all"
                            | "caches"
                            | "installers"
                            | "developer"
                            | "social"
                            | "media"
                            | "documents"
                            | "trash"
                    ) {
                        opts.auto_clear = Some(lower);
                    }
                    i += 1;
                }
            }
            arg if arg.starts_with("--tweaks=") => {
                let choices = &arg["--tweaks=".len()..];
                if choices
                    .bytes()
                    .all(|b| b.is_ascii_hexdigit() || matches!(b, b'u' | b'-' | b','))
                {
                    opts.tweaks = Some(choices.to_owned());
                }
            }
            _ => {}
        }
        i += 1;
    }
    opts
}
