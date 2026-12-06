//! The service's executable: the service itself, its `pin` command, or (started by the
//! service, for itself) the image worker.

use std::process::ExitCode;

fn main() -> ExitCode {
    if std::env::args().nth(1).as_deref() == Some(fragscrape::catalog::image_worker::COMMAND) {
        return fragscrape::catalog::image_worker::main();
    }
    fragscrape::cli::main()
}
