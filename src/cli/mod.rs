//! What the executable does: run the service ([`serve`]), or one of its commands
//! ([`pin`]). The image worker, a third thing the same executable can be, is started by
//! `main` itself before anything here (catalog/image_worker.rs).

use std::collections::HashMap;
use std::process::ExitCode;

use crate::config::Config;

pub mod pin;
pub mod serve;

/// The file settings may be kept in, beside where the service is started
const ENV_FILE: &str = ".env";

/// What the executable is asked to do when it is asked for what it cannot do
const USAGE: &str = "Usage: fragscrape            run the service\n       fragscrape pin ...    pin a cut-out by hand (fragscrape pin, for its commands)";

/// The settings a file of `NAME=value` lines holds (the `.env` file, read by `dotenvy`).
/// A failure names the line by its number and never repeats anything of it: the file
/// holds keys.
fn settings_in(file: &[u8]) -> Result<HashMap<String, String>, String> {
    // A byte order mark before the first name is not part of it (`dotenv` reads past it too)
    let file = file.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(file);
    let mut settings = HashMap::new();
    for line in dotenvy::from_read_iter(file) {
        match line {
            Ok((name, value)) => {
                settings.insert(name, value);
            }
            // What could not be read is handed back as it stands in the file, from the start of its line
            Err(dotenvy::Error::LineParse(unread, _)) => {
                let text = String::from_utf8_lossy(file);
                let number = text.find(unread.as_str()).map_or_else(String::new, |at| format!(", line {}", text[..at].matches('\n').count() + 1));
                return Err(format!("{ENV_FILE}{number}: not a setting as NAME=value (nothing of the line is repeated here)"));
            }
            Err(_) => return Err(format!("{ENV_FILE} cannot be read")),
        }
    }
    Ok(settings)
}

/// The service's settings: this process's environment, and for what it does not set, the
/// `.env` file where the service was started, if there is one (`dotenv.config()`). Nothing
/// read from the file is ever printed or logged.
fn settings() -> Result<Config, String> {
    let file = match std::fs::read(ENV_FILE) {
        Ok(file) => settings_in(&file)?,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => HashMap::new(),
        Err(err) => return Err(format!("{ENV_FILE} cannot be read: {err}")),
    };
    settings_from(|name| std::env::var(name).ok(), &file)
}

/// The settings of an environment, with a file's for what the environment does not set
/// (a variable that is set, even to nothing, is not the file's to give).
fn settings_from(env: impl Fn(&str) -> Option<String>, file: &HashMap<String, String>) -> Result<Config, String> {
    Config::load(|name| env(name).or_else(|| file.get(name).cloned())).map_err(|err| format!("Invalid configuration: {err}"))
}

/// The executable, once it is known not to be an image worker. Ends with 0 when what was
/// asked was done, 1 when it failed, 2 when it was not understood.
pub fn main() -> ExitCode {
    // `/health` counts the uptime from here
    crate::api::routes::started();
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let command = arguments.first().map(String::as_str);
    if !matches!(command, None | Some("pin")) {
        eprintln!("{USAGE}");
        return ExitCode::from(2);
    }
    let config = match settings() {
        Ok(config) => config,
        Err(fault) => {
            eprintln!("{fault}");
            return ExitCode::FAILURE;
        }
    };
    match command {
        Some(_) => pin::main(&config, arguments.get(1..).unwrap_or_default()),
        None => serve::main(config),
    }
}

#[cfg(test)]
#[path = "mod_test.rs"]
mod tests;
