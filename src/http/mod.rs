//! The HTTP server: connections, routing, request and response, and what every answer gets.
//!
//! This is what Express and its middleware were to the TypeScript, on hyper: an [`App`]
//! holds the routes and what runs before them, [`Server`] reads requests off connections
//! for it, and [`App::handle`] answers a [`Request`] made by hand, for tests.
//!
//! ```ignore
//! let mut app = App::new(Trust::new(&config.api.trust_proxy)?);
//! app.scope("/api", RateLimit::new(options).middleware());
//! app.scope("/api", api_key_auth(&config.api.api_keys));
//! app.get("/api/perfumes/:id", |request| async move {
//!     let id = validate::params(&request, object(|o| o.field("id", positive_int_param("id"))))?;
//!     Ok(Response::success(&service::detail(id).await?))
//! });
//! let server = Server::bind(Server::everywhere(config.api.port), Rc::new(app), Limits::default()).await?;
//! ```
//!
//! It behaves as HTTP says, and where Express did otherwise it does not follow: paths are
//! matched as written (Express ignores case), a known path asked with another method is
//! answered 405 with `Allow` (Express: 404), and `OPTIONS` 204 with `Allow`.

pub mod app;
pub mod body;
pub mod client;
pub mod input;
pub mod rate_limit;
pub mod request;
pub mod response;
pub mod router;
pub mod security;
pub mod server;

pub use app::{Answering, App, Flow, Middleware};
pub use client::{ClientAddr, Trust};
pub use input::{Input, Query};
pub use rate_limit::RateLimit;
pub use request::Request;
pub use response::Response;
pub use router::Route;
pub use server::{Limits, Server};
