//! The service's settings, read once from the environment and checked before anything starts.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;
use std::sync::LazyLock;

use regex::Regex;

use crate::catalog::markets::{MARKETS, Market, market_names};
use crate::js;
use crate::logger::Level;

/// Where the service runs (`NODE_ENV`, kept under that name: deployments set it).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Environment {
    Development,
    Production,
    Test,
}

impl Environment {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Development => "development",
            Self::Production => "production",
            Self::Test => "test",
        }
    }
}

/// Which addresses in front of the service are its own reverse proxies (`TRUST_PROXY`):
/// their `X-Forwarded-For` and `X-Forwarded-Proto` are believed, so that rate limits count
/// the real client and links carry the real scheme.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TrustProxy {
    /// Nobody: the client is whoever connects
    None,
    /// Everybody: the client is the first address of `X-Forwarded-For`
    All,
    /// This many proxies stand in front
    Hops(u32),
    /// The proxies at these addresses: a comma-separated list of addresses, networks
    /// ("10.0.0.0/8") and the names "loopback", "linklocal", "uniquelocal"
    List(String),
}

#[derive(Clone, PartialEq)]
pub struct Api {
    pub port: u16,
    pub environment: Environment,
    pub trust_proxy: TrustProxy,
    /// Keys accepted on every `/api/*` request; none: the API is open
    pub api_keys: Vec<String>,
    /// Refuse to start without a key
    pub require_api_key: bool,
    /// Base address of image links in answers, without a trailing slash; empty: the request's host
    pub public_url: String,
}

impl std::fmt::Debug for Api {
    /// API keys are never printed.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Api")
            .field("port", &self.port)
            .field("environment", &self.environment)
            .field("trust_proxy", &self.trust_proxy)
            .field("api_keys", &format_args!("<{} keys>", self.api_keys.len()))
            .field("require_api_key", &self.require_api_key)
            .field("public_url", &self.public_url)
            .finish()
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Logging {
    pub level: Level,
    /// The console's level in production (`LOG_CONSOLE_LEVEL`)
    pub console_level: Level,
    pub file_max_size_mb: f64,
    pub file_max_files: usize,
    /// Folder of the log files (`LOG_DIR`)
    pub directory: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RateLimit {
    pub window_ms: u64,
    pub max_requests: u64,
}

/// Shop prices (catalog/markets.rs): the market this server sees by itself, and the
/// proxies other markets are asked through.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Offers {
    pub home_market: Market,
    pub proxies: BTreeMap<Market, String>,
}

/// Prices by web search, for perfumes no shop list carries (catalog/web_prices.rs): the key
/// of the Vercel AI Gateway the search is made through (without one there is no such
/// search), and the model that reads the search results.
#[derive(Clone, PartialEq, Eq)]
pub struct PriceSearch {
    pub key: Option<String>,
    pub model: String,
}

impl std::fmt::Debug for PriceSearch {
    /// The key is never printed.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PriceSearch").field("key", &self.key.as_ref().map(|_| "<set>")).field("model", &self.model).finish()
    }
}

/// Background removal: the model, its folder, its CPU threads and how long it stays loaded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BackgroundModel {
    /// `BG_MODEL` as set, or "bria"; a name that is no model means "bria" (catalog/image_ai.rs)
    pub name: String,
    pub directory: String,
    pub threads: usize,
    /// `BG_MODEL_IDLE_SECONDS`: the image worker, which holds the model in memory, stops
    /// when it has had no image for this long, and starts again with the next one
    /// (catalog/image_worker.rs). 0: it never stops.
    pub idle_seconds: u64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Config {
    pub api: Api,
    /// The SQLite database file
    pub database_path: String,
    pub logging: Logging,
    pub rate_limit: RateLimit,
    /// The first data source's address
    pub scraper_base_url: String,
    pub offers: Offers,
    pub price_search: PriceSearch,
    pub background_model: BackgroundModel,
    /// `SECOND_SOURCE=false` turns off the second data source: the background cross-check
    /// and the lookup of new perfumes by name; stored data keeps being served
    pub second_source: bool,
    /// `NAME_SEARCH=false` turns off only the lookup of new perfumes by name
    pub name_search: bool,
}

static PROXY: LazyLock<Regex> = LazyLock::new(|| Regex::new(&format!(r"^http://[^{}/@]+:[0-9]+$", js::SPACE)).expect("valid"));
static MODEL: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[a-z0-9-]+/[a-z0-9.-]+$").expect("valid"));
static DIGITS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[0-9]+$").expect("valid"));

impl Config {
    /// The settings in this process's environment.
    pub fn from_env() -> Result<Self, String> {
        Self::load(|name| std::env::var(name).ok())
    }

    /// The settings `env` gives, checked. The error says which setting is wrong, and never
    /// repeats a key.
    pub fn load(env: impl Fn(&str) -> Option<String>) -> Result<Self, String> {
        // An empty setting is no setting
        let set = |name: &str| env(name).filter(|value| !value.is_empty());
        let trimmed = |name: &str| env(name).map(|value| js::trim(&value).to_owned()).filter(|value| !value.is_empty());
        let integer = |name: &str, default: i64| -> Result<i64, String> {
            match set(name) {
                None => Ok(default),
                Some(value) => js::parse_int(&value).ok_or_else(|| format!("{name} must be a number")),
            }
        };
        let level = |name: &str, default: Level| -> Result<Level, String> {
            match set(name) {
                None => Ok(default),
                Some(value) => Level::named(&value).ok_or_else(|| format!("{name} must be one of error, warn, info, debug")),
            }
        };

        let environment = match set("NODE_ENV").as_deref() {
            None | Some("development") => Environment::Development,
            Some("production") => Environment::Production,
            Some("test") => Environment::Test,
            Some(_) => return Err("NODE_ENV must be one of development, production, test".into()),
        };
        let port = u16::try_from(integer("PORT", 3000)?).map_err(|_| "PORT must be a port number".to_owned())?;
        let trust_proxy = match set("TRUST_PROXY") {
            None => TrustProxy::None,
            Some(value) if value == "false" => TrustProxy::None,
            Some(value) if value == "true" => TrustProxy::All,
            Some(value) if DIGITS.is_match(&value) => TrustProxy::Hops(value.parse().map_err(|_| "TRUST_PROXY: too many hops".to_owned())?),
            Some(value) => TrustProxy::List(value),
        };
        let api_keys: Vec<String> = env("API_KEYS").unwrap_or_default().split(',').map(|key| js::trim(key).to_owned()).filter(|key| !key.is_empty()).collect();
        if api_keys.iter().any(|key| js::len(key) < 16) {
            return Err("API keys must be at least 16 characters".into());
        }

        let file_max_size_mb = match set("LOG_FILE_MAX_SIZE_MB") {
            None => 5.0,
            Some(value) => Some(js::parse_float(&value)).filter(|mb| mb.is_finite() && *mb > 0.0).ok_or("LOG_FILE_MAX_SIZE_MB must be a number")?,
        };
        let file_max_files = usize::try_from(integer("LOG_FILE_MAX_FILES", 5)?).ok().filter(|files| *files > 0).ok_or("LOG_FILE_MAX_FILES must be a number")?;
        let positive = |name: &str, default: i64| -> Result<u64, String> {
            u64::try_from(integer(name, default)?).ok().filter(|n| *n > 0).ok_or_else(|| format!("{name} must be a positive number"))
        };

        let scraper_base_url = set("SCRAPER_BASE_URL").unwrap_or_else(|| "https://www.parfumo.com".into());
        if url::Url::parse(&scraper_base_url).is_err() {
            return Err("SCRAPER_BASE_URL must be an address".into());
        }

        let home_name = trimmed("OFFERS_HOME_MARKET").map_or_else(|| "us".to_owned(), |name| name.to_lowercase());
        let home_market = Market::named(&home_name).ok_or_else(|| format!("OFFERS_HOME_MARKET must be one of {}", market_names()))?;
        let mut proxies = BTreeMap::new();
        for market in MARKETS {
            if let Some(proxy) = trimmed(&format!("OFFERS_{}_PROXY", market.as_str().to_uppercase())) {
                if !PROXY.is_match(&proxy) {
                    return Err("a market's proxy (OFFERS_EU_PROXY, OFFERS_US_PROXY) must look like http://host:port".into());
                }
                proxies.insert(market, proxy);
            }
        }
        if proxies.contains_key(&home_market) {
            return Err("the home market (OFFERS_HOME_MARKET) is asked directly: it takes no proxy".into());
        }

        let key = trimmed("AI_GATEWAY_API_KEY");
        if key.as_deref().is_some_and(|key| js::len(key) < 16) {
            return Err("AI_GATEWAY_API_KEY is too short to be a key".into());
        }
        let model = trimmed("PRICE_SEARCH_MODEL").unwrap_or_else(|| "google/gemini-3.7-flash".into());
        if !MODEL.is_match(&model) {
            return Err("PRICE_SEARCH_MODEL must look like provider/model".into());
        }

        Ok(Self {
            api: Api {
                port,
                environment,
                trust_proxy,
                api_keys,
                require_api_key: env("REQUIRE_API_KEY").as_deref() == Some("true"),
                public_url: env("PUBLIC_URL").unwrap_or_default().trim_end_matches('/').to_owned(),
            },
            database_path: set("DATABASE_PATH").unwrap_or_else(|| "./data/fragscrape.db".into()),
            logging: Logging {
                level: level("LOG_LEVEL", Level::Info)?,
                console_level: level("LOG_CONSOLE_LEVEL", Level::Warn)?,
                file_max_size_mb,
                file_max_files,
                directory: set("LOG_DIR").unwrap_or_else(|| "logs".into()),
            },
            rate_limit: RateLimit { window_ms: positive("RATE_LIMIT_WINDOW_MS", 900_000)?, max_requests: positive("RATE_LIMIT_MAX_REQUESTS", 100)? },
            scraper_base_url,
            offers: Offers { home_market, proxies },
            price_search: PriceSearch { key, model },
            background_model: BackgroundModel {
                name: set("BG_MODEL").unwrap_or_else(|| "bria".into()),
                directory: set("BG_MODEL_DIR").unwrap_or_else(|| "/app/models".into()),
                threads: usize::try_from(integer("BG_MODEL_THREADS", 2)?)
                    .ok()
                    .filter(|threads| *threads > 0)
                    .ok_or("BG_MODEL_THREADS must be a positive number")?,
                idle_seconds: u64::try_from(integer("BG_MODEL_IDLE_SECONDS", 120)?).map_err(|_| "BG_MODEL_IDLE_SECONDS must be 0 or more")?,
            },
            second_source: env("SECOND_SOURCE").as_deref() != Some("false"),
            name_search: env("NAME_SEARCH").as_deref() != Some("false"),
        })
    }

    /// The settings with nothing set: what a test starts from.
    pub fn defaults() -> Self {
        Self::load(|_| None).expect("the defaults are valid")
    }
}

thread_local! {
    static CURRENT: RefCell<Option<Rc<Config>>> = const { RefCell::new(None) };
}

/// The settings in force on this thread: those given with [`set`], else this process's
/// environment (read on first use).
///
/// # Panics
/// When the environment's settings are invalid and none were given: the service checks
/// them at its start ([`Config::from_env`]) and never gets here with invalid ones.
pub fn get() -> Rc<Config> {
    CURRENT.with_borrow_mut(|current| {
        current.get_or_insert_with(|| Rc::new(Config::from_env().unwrap_or_else(|err| panic!("Invalid configuration: {err}")))).clone()
    })
}

/// Put `config` in force on this thread: at the service's start, and in a test.
pub fn set(config: Config) {
    CURRENT.set(Some(Rc::new(config)));
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::*;

    fn load(env: &[(&str, &str)]) -> Result<Config, String> {
        let env: HashMap<String, String> = env.iter().map(|(name, value)| ((*name).to_owned(), (*value).to_owned())).collect();
        Config::load(|name| env.get(name).cloned())
    }

    // --- the settings for prices by web search ---

    #[test]
    fn with_no_key_there_is_no_search_and_the_model_has_a_default() {
        assert_eq!(load(&[]).unwrap().price_search, PriceSearch { key: None, model: "google/gemini-3.7-flash".into() });
        assert_eq!(load(&[("AI_GATEWAY_API_KEY", "   ")]).unwrap().price_search.key, None);
    }

    #[test]
    fn take_a_key_and_another_model() {
        let search = load(&[("AI_GATEWAY_API_KEY", " key-0123456789abcdefghij "), ("PRICE_SEARCH_MODEL", "openai/gpt-6-luna")]).unwrap().price_search;
        assert_eq!(search, PriceSearch { key: Some("key-0123456789abcdefghij".into()), model: "openai/gpt-6-luna".into() });
    }

    #[test]
    fn refuse_a_key_too_short_to_be_one_or_a_model_that_is_none_and_say_why_without_the_key() {
        let said = load(&[("AI_GATEWAY_API_KEY", "short-secret")]).unwrap_err();
        assert!(said.contains("AI_GATEWAY_API_KEY is too short"));
        assert!(!said.contains("short-secret"));
        let said = load(&[("PRICE_SEARCH_MODEL", "gemini flash")]).unwrap_err();
        assert!(said.contains("PRICE_SEARCH_MODEL must look like provider/model"));
    }

    #[test]
    fn a_key_is_never_printed() {
        let config = load(&[("AI_GATEWAY_API_KEY", "key-0123456789abcdefghij")]).unwrap();
        assert!(!format!("{config:?}").contains("key-0123456789abcdefghij"));
    }

    // --- the settings for shop prices ---

    #[test]
    fn with_nothing_set_this_server_sees_the_us_shops_and_no_other_market_is_reached() {
        assert_eq!(load(&[]).unwrap().offers, Offers { home_market: Market::Us, proxies: BTreeMap::new() });
    }

    #[test]
    fn take_a_proxy_per_market_and_the_home_market_in_either_case() {
        let offers = load(&[("OFFERS_EU_PROXY", " http://100.68.15.55:13128 ")]).unwrap().offers;
        assert_eq!(offers, Offers { home_market: Market::Us, proxies: BTreeMap::from([(Market::Eu, "http://100.68.15.55:13128".into())]) });
        let offers = load(&[("OFFERS_HOME_MARKET", "EU"), ("OFFERS_US_PROXY", "http://proxy.example:8080")]).unwrap().offers;
        assert_eq!(offers, Offers { home_market: Market::Eu, proxies: BTreeMap::from([(Market::Us, "http://proxy.example:8080".into())]) });
        // An empty setting is no setting
        assert_eq!(load(&[("OFFERS_EU_PROXY", "")]).unwrap().offers, Offers { home_market: Market::Us, proxies: BTreeMap::new() });
    }

    #[test]
    fn refuse_a_market_that_is_none_a_proxy_that_is_no_plain_address_or_a_proxy_for_the_home_market() {
        assert!(load(&[("OFFERS_HOME_MARKET", "asia")]).unwrap_err().contains("OFFERS_HOME_MARKET must be one of eu, us"));
        for proxy in [
            "100.68.15.55:13128",
            "https://proxy.example:8080",
            "http://user:secret@proxy.example:8080",
            "http://proxy.example",
            "http://proxy.example:8080/path",
        ] {
            assert!(load(&[("OFFERS_EU_PROXY", proxy)]).unwrap_err().contains("must look like http://host:port"), "{proxy}");
        }
        assert!(load(&[("OFFERS_US_PROXY", "http://proxy.example:8080")]).unwrap_err().contains("it takes no proxy"));
        assert!(load(&[("OFFERS_HOME_MARKET", "eu"), ("OFFERS_EU_PROXY", "http://proxy.example:8080")]).is_err());
    }

    // --- everything else ---

    #[test]
    fn the_defaults_are_those_of_a_development_machine() {
        let config = Config::defaults();
        assert_eq!(config.api.port, 3000);
        assert_eq!(config.api.environment, Environment::Development);
        assert_eq!(config.api.trust_proxy, TrustProxy::None);
        assert!(config.api.api_keys.is_empty());
        assert!(!config.api.require_api_key);
        assert_eq!(config.api.public_url, "");
        assert_eq!(config.database_path, "./data/fragscrape.db");
        assert_eq!(
            config.logging,
            Logging { level: Level::Info, console_level: Level::Warn, file_max_size_mb: 5.0, file_max_files: 5, directory: "logs".into() }
        );
        assert_eq!(config.rate_limit, RateLimit { window_ms: 900_000, max_requests: 100 });
        assert_eq!(config.scraper_base_url, "https://www.parfumo.com");
        assert_eq!(config.background_model, BackgroundModel { name: "bria".into(), directory: "/app/models".into(), threads: 2, idle_seconds: 120 });
        assert!(config.second_source && config.name_search);
    }

    #[test]
    fn keys_are_split_trimmed_and_must_be_long_enough() {
        let config = load(&[("API_KEYS", " 0123456789abcdef , ,fedcba9876543210x"), ("REQUIRE_API_KEY", "true")]).unwrap();
        assert_eq!(config.api.api_keys, ["0123456789abcdef", "fedcba9876543210x"]);
        assert!(config.api.require_api_key);
        let said = load(&[("API_KEYS", "0123456789abcdef,short")]).unwrap_err();
        assert_eq!(said, "API keys must be at least 16 characters");
    }

    #[test]
    fn trust_in_proxies_is_none_all_a_number_of_hops_or_a_list() {
        let trust = |value: &str| load(&[("TRUST_PROXY", value)]).unwrap().api.trust_proxy;
        assert_eq!(trust("false"), TrustProxy::None);
        assert_eq!(trust("true"), TrustProxy::All);
        assert_eq!(trust("1"), TrustProxy::Hops(1));
        assert_eq!(trust("loopback, 10.0.0.0/8"), TrustProxy::List("loopback, 10.0.0.0/8".into()));
    }

    #[test]
    fn the_public_address_loses_its_trailing_slashes() {
        assert_eq!(load(&[("PUBLIC_URL", "https://fragrance.example.com//")]).unwrap().api.public_url, "https://fragrance.example.com");
    }

    #[test]
    fn a_setting_that_is_no_number_level_or_address_is_refused_by_name() {
        assert_eq!(load(&[("PORT", "http")]).unwrap_err(), "PORT must be a number");
        assert_eq!(load(&[("PORT", "70000")]).unwrap_err(), "PORT must be a port number");
        assert_eq!(load(&[("NODE_ENV", "staging")]).unwrap_err(), "NODE_ENV must be one of development, production, test");
        assert_eq!(load(&[("LOG_LEVEL", "verbose")]).unwrap_err(), "LOG_LEVEL must be one of error, warn, info, debug");
        assert_eq!(load(&[("RATE_LIMIT_MAX_REQUESTS", "0")]).unwrap_err(), "RATE_LIMIT_MAX_REQUESTS must be a positive number");
        assert_eq!(load(&[("SCRAPER_BASE_URL", "parfumo")]).unwrap_err(), "SCRAPER_BASE_URL must be an address");
        assert_eq!(load(&[("BG_MODEL_THREADS", "0")]).unwrap_err(), "BG_MODEL_THREADS must be a positive number");
        // How long the model stays in memory without work: 0 is for ever
        assert_eq!(load(&[("BG_MODEL_IDLE_SECONDS", "0")]).unwrap().background_model.idle_seconds, 0);
        assert_eq!(load(&[("BG_MODEL_IDLE_SECONDS", "900")]).unwrap().background_model.idle_seconds, 900);
        assert_eq!(load(&[("BG_MODEL_IDLE_SECONDS", "")]).unwrap().background_model.idle_seconds, 120);
        assert_eq!(load(&[("BG_MODEL_IDLE_SECONDS", "-1")]).unwrap_err(), "BG_MODEL_IDLE_SECONDS must be 0 or more");
        assert_eq!(load(&[("BG_MODEL_IDLE_SECONDS", "soon")]).unwrap_err(), "BG_MODEL_IDLE_SECONDS must be a number");
    }

    #[test]
    fn the_sources_are_switched_off_only_by_the_word_false() {
        let config = load(&[("SECOND_SOURCE", "false"), ("NAME_SEARCH", "0")]).unwrap();
        assert!(!config.second_source);
        assert!(config.name_search);
    }

    #[test]
    fn a_thread_keeps_the_settings_it_was_given() {
        let mut config = Config::defaults();
        config.api.port = 4321;
        set(config);
        assert_eq!(get().api.port, 4321);
    }
}
