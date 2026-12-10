use std::env;
use std::path::{Path, PathBuf};

pub const DEFAULT_APP_FOLDER_NAME: &str = "SteamFinancialWidget";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProfileOptions {
    pub profile_name: Option<String>,
}

impl ProfileOptions {
    pub fn default_profile() -> Self {
        Self { profile_name: None }
    }

    pub fn is_default(&self) -> bool {
        self.profile_name.is_none()
    }

    pub fn mutex_name(&self) -> String {
        match &self.profile_name {
            None => r"Local\SteamFinancialWidget.Singleton".to_string(),
            Some(name) => format!(r"Local\SteamFinancialWidget.Singleton.{name}"),
        }
    }

    pub fn activate_message_name(&self) -> String {
        match &self.profile_name {
            None => "SteamFinancialWidget.ShowMe".to_string(),
            Some(name) => format!("SteamFinancialWidget.ShowMe.{name}"),
        }
    }

    pub fn startup_value_name(&self) -> String {
        match &self.profile_name {
            None => "SteamFinancialWidget".to_string(),
            Some(name) => format!("SteamFinancialWidget ({name})"),
        }
    }

    pub fn display_suffix(&self) -> String {
        match &self.profile_name {
            None => String::new(),
            Some(name) => format!(" [{name}]"),
        }
    }

    pub fn parse_args<S: AsRef<str>>(args: &[S]) -> Self {
        let mut i = 0;
        while i < args.len() {
            let arg = args[i].as_ref();
            if arg.eq_ignore_ascii_case("--profile") || arg.eq_ignore_ascii_case("-p") {
                if i + 1 < args.len() {
                    return Self::from_raw(args[i + 1].as_ref());
                }
            } else if arg.len() > 10 && arg[..10].eq_ignore_ascii_case("--profile=") {
                return Self::from_raw(&arg[10..]);
            }
            i += 1;
        }
        Self::default_profile()
    }

    pub fn from_raw(raw: &str) -> Self {
        Self {
            profile_name: sanitize(raw),
        }
    }

    pub fn data_directory(&self, local_app_data_override: Option<&Path>) -> PathBuf {
        let base = match local_app_data_override {
            Some(p) => p.to_path_buf(),
            None => env::var_os("LOCALAPPDATA")
                .map(PathBuf::from)
                .unwrap_or_else(|| PathBuf::from(".")),
        };
        let root = base.join(DEFAULT_APP_FOLDER_NAME);
        match &self.profile_name {
            None => root,
            Some(name) => root.join("profiles").join(name),
        }
    }

    pub fn build_startup_command(&self, exe_path: &str) -> String {
        match &self.profile_name {
            None => format!("\"{exe_path}\""),
            Some(name) => format!("\"{exe_path}\" --profile {name}"),
        }
    }
}

pub fn sanitize(raw: &str) -> Option<String> {
    let cleaned: String = raw
        .trim()
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-')
        .take(32)
        .collect();
    if cleaned.is_empty() || cleaned.eq_ignore_ascii_case("default") {
        None
    } else {
        Some(cleaned)
    }
}
