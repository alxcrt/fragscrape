use super::*;

fn file(text: &str) -> Result<HashMap<String, String>, String> {
    settings_in(text.as_bytes())
}

#[test]
fn the_settings_file_is_read_line_by_line_as_name_and_value() {
    let read = file("# the service\nPORT=3001\n\nAPI_KEYS=\"first-key-0123456789abcdef,second-key-0123456789abcdef\"\nexport LOG_LEVEL=debug\nPUBLIC_URL='https://fragrance.example.com'\n").unwrap();
    assert_eq!(read.len(), 4);
    assert_eq!(read["PORT"], "3001");
    assert_eq!(read["API_KEYS"], "first-key-0123456789abcdef,second-key-0123456789abcdef");
    assert_eq!(read["LOG_LEVEL"], "debug");
    assert_eq!(read["PUBLIC_URL"], "https://fragrance.example.com");
    assert!(file("").unwrap().is_empty());
    // A byte order mark an editor left is not part of the first name
    assert_eq!(file("\u{feff}PORT=3002\n").unwrap()["PORT"], "3002");
}

#[test]
fn a_line_that_is_no_setting_is_named_by_its_number_and_nothing_of_it_is_repeated() {
    let fault = file("PORT=3001\nAPI_KEYS=a-key-that-must-not-be-printed with a space\nLOG_LEVEL=debug\n").unwrap_err();
    assert_eq!(fault, ".env, line 2: not a setting as NAME=value (nothing of the line is repeated here)");
    let fault = file("not a setting at all, with a-key-that-must-not-be-printed\n").unwrap_err();
    assert!(fault.starts_with(".env, line 1: ") && !fault.contains("must-not-be-printed"), "{fault}");
    // A value whose quote is never closed: named by the line it begins on
    let fault = file("PORT=3001\n\nAPI_KEYS=\"a-key-that-must-not-be-printed\nLOG_LEVEL=debug\n").unwrap_err();
    assert_eq!(fault, ".env, line 3: not a setting as NAME=value (nothing of the line is repeated here)");
}

#[test]
fn the_environment_s_word_stands_before_the_file_s() {
    let in_file = file("PORT=3001\nREQUIRE_API_KEY=true\nLOG_LEVEL=debug\n").unwrap();
    let env = |name: &str| match name {
        "PORT" => Some("4000".to_owned()),
        // Set to nothing: still not the file's to give
        "LOG_LEVEL" => Some(String::new()),
        _ => None,
    };
    let config = settings_from(env, &in_file).unwrap();
    assert_eq!((config.api.port, config.api.require_api_key, config.logging.level), (4000, true, crate::logger::Level::Info));
    // A setting that is wrong is named, whichever of the two gave it, and never a key
    let wrong = file("PORT=many\nAPI_KEYS=a-key-that-must-not-be-printed-0123\n").unwrap();
    let fault = settings_from(|_| None, &wrong).unwrap_err();
    assert_eq!(fault, "Invalid configuration: PORT must be a number");
}
