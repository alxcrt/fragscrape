use http::StatusCode;

use super::*;
use crate::errors::Result;
use crate::http::{Request, Response};

/// A route that answers with `status`, to tell the routes apart.
fn answering(status: u16) -> Handler {
    Handler::Now(Rc::new(move |_: &Request| -> Result<Response> { Ok(Response::new(StatusCode::OK).status(status)) }))
}

/// The routes of the API, as simple.ts and index.ts have them.
fn routes() -> Router {
    let mut router = Router::default();
    router.add(Method::GET, "/", answering(200));
    router.add(Method::GET, "/health", answering(201));
    router.add(Method::GET, "/api/perfumes", answering(202));
    router.add(Method::GET, "/api/perfumes/:id", answering(203));
    router.add(Method::GET, "/api/perfumes/:id/prices", answering(204));
    router.add(Method::POST, "/api/prices", answering(205));
    router.add(Method::GET, "/api/match", answering(206));
    router.add(Method::POST, "/api/match", answering(207));
    router.add(Method::GET, "/api/brands/:name", answering(208));
    router.add(Method::GET, "/images/:id.:ext(webp|avif|png|jpg|jpeg)", answering(209));
    router
}

/// Which route a request finds (by the status it answers with), and what its path names.
fn found(router: &Router, method: Method, path: &str) -> Option<(u16, Vec<(String, String)>)> {
    let Found::Route(route, params) = router.find(&method, path) else { return None };
    let mut request = Request::new(method, path);
    let names: Vec<String> = params.iter().flat_map(|params| params.names.iter().map(ToString::to_string)).collect();
    if let Some(params) = params {
        request.set_params(params);
    }
    let Handler::Now(answer) = &route.handler else { return None };
    let status = answer(&request).ok()?.status.as_u16();
    let named = names.into_iter().map(|name| (name.clone(), request.param(&name).unwrap_or_default().into_owned())).collect();
    Some((status, named))
}

fn named(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
    pairs.iter().map(|(name, value)| ((*name).to_owned(), (*value).to_owned())).collect()
}

#[test]
fn a_path_without_names_is_found_as_it_is_written() {
    let router = routes();
    assert_eq!(found(&router, Method::GET, "/"), Some((200, vec![])));
    assert_eq!(found(&router, Method::GET, "/health"), Some((201, vec![])));
    assert_eq!(found(&router, Method::GET, "/api/perfumes"), Some((202, vec![])));
    assert_eq!(found(&router, Method::POST, "/api/prices"), Some((205, vec![])));
    // The method chooses among the routes of one path
    assert_eq!(found(&router, Method::GET, "/api/match"), Some((206, vec![])));
    assert_eq!(found(&router, Method::POST, "/api/match"), Some((207, vec![])));
    // One slash at the end is overlooked, and no more than one
    assert_eq!(found(&router, Method::GET, "/health/"), Some((201, vec![])));
    assert!(matches!(router.find(&Method::GET, "/health//"), Found::Nowhere));
    assert!(matches!(router.find(&Method::GET, "/Health"), Found::Route(..)));
    assert!(matches!(router.find(&Method::GET, "/api"), Found::Nowhere));
    assert!(matches!(router.find(&Method::GET, "/api/perfume"), Found::Nowhere));
    assert!(matches!(router.find(&Method::GET, "/api/perfumes/1/prices/2"), Found::Nowhere));
    assert!(matches!(router.find(&Method::GET, ""), Found::Nowhere));
}

#[test]
fn a_named_part_is_what_stands_in_its_place() {
    let router = routes();
    assert_eq!(found(&router, Method::GET, "/api/perfumes/9828"), Some((203, named(&[("id", "9828")]))));
    assert_eq!(found(&router, Method::GET, "/api/perfumes/9828/"), Some((203, named(&[("id", "9828")]))));
    assert_eq!(found(&router, Method::GET, "/api/perfumes/9828/prices"), Some((204, named(&[("id", "9828")]))));
    // Whatever stands there: saying what it may be is the route's part
    assert_eq!(found(&router, Method::GET, "/api/perfumes/abc"), Some((203, named(&[("id", "abc")]))));
    // ... decoded
    assert_eq!(found(&router, Method::GET, "/API/Brands/Tom%20Ford"), Some((208, named(&[("name", "Tom Ford")]))));
    assert_eq!(found(&router, Method::GET, "/api/brands/Herm%C3%A8s"), Some((208, named(&[("name", "Hermès")]))));
    assert_eq!(found(&router, Method::GET, "/api/brands/a%2Fb"), Some((208, named(&[("name", "a/b")]))));
    // Nothing is no part
    assert!(matches!(router.find(&Method::GET, "/api/brands/"), Found::Nowhere));
    assert!(matches!(router.find(&Method::GET, "/api/perfumes//prices"), Found::Nowhere));
    assert!(matches!(router.find(&Method::GET, "/api/brands/a/b"), Found::Nowhere));
    // What is not properly encoded names nothing
    assert!(matches!(router.find(&Method::GET, "/api/brands/100%"), Found::Malformed));
    assert!(matches!(router.find(&Method::GET, "/api/brands/%zz"), Found::Malformed));
    assert!(matches!(router.find(&Method::GET, "/api/brands/%ff"), Found::Malformed));
}

#[test]
fn an_image_is_named_by_its_id_and_one_of_the_kinds_of_file() {
    let router = routes();
    let image = |id: &str, ext: &str| Some((209, named(&[("id", id), ("ext", ext)])));
    for ext in ["webp", "avif", "png", "jpg", "jpeg"] {
        assert_eq!(found(&router, Method::GET, &format!("/images/9828.{ext}")), image("9828", ext));
    }
    // The id is as little as will do, as in Express's pattern, and what it then is is the route's to say
    assert_eq!(found(&router, Method::GET, "/images/12.5.webp"), image("12.5", "webp"));
    assert_eq!(found(&router, Method::GET, "/images/a.png.jpg"), image("a.png", "jpg"));
    assert_eq!(found(&router, Method::GET, "/images/x.webp.webp"), image("x.webp", "webp"));
    assert_eq!(found(&router, Method::GET, "/images/..png"), image(".", "png"));
    assert_eq!(found(&router, Method::GET, "/Images/9828.WEBP"), image("9828", "WEBP"));
    for nowhere in ["/images/9828", "/images/9828.gif", "/images/9828.webpx", "/images/9828.", "/images/.webp", "/images/1/2.webp", "/images/9828.jpgjpeg"] {
        assert!(matches!(router.find(&Method::GET, nowhere), Found::Nowhere), "{nowhere}");
    }
}

#[test]
fn a_path_asked_in_a_way_it_has_no_route_for_says_which_ways_it_has() {
    let router = routes();
    let allowed = |method: Method, path: &str| match router.find(&method, path) {
        Found::WrongMethod(allow) => format!("405 {}", allow.to_str().unwrap()),
        Found::Options(allow) => format!("204 {}", allow.to_str().unwrap()),
        Found::Route(..) => "a route".to_owned(),
        Found::Malformed | Found::Nowhere => "nothing".to_owned(),
    };
    assert_eq!(allowed(Method::POST, "/api/perfumes"), "405 GET, HEAD, OPTIONS");
    assert_eq!(allowed(Method::DELETE, "/api/perfumes/7"), "405 GET, HEAD, OPTIONS");
    assert_eq!(allowed(Method::GET, "/api/prices"), "405 POST, OPTIONS");
    assert_eq!(allowed(Method::PUT, "/api/match"), "405 GET, HEAD, POST, OPTIONS");
    assert_eq!(allowed(Method::OPTIONS, "/api/match"), "204 GET, HEAD, POST, OPTIONS");
    assert_eq!(allowed(Method::OPTIONS, "/images/1.webp"), "204 GET, HEAD, OPTIONS");
    assert_eq!(allowed(Method::OPTIONS, "/nowhere"), "nothing");
    // A route for GET answers HEAD, and no other
    assert_eq!(found(&router, Method::HEAD, "/api/perfumes/7"), Some((203, named(&[("id", "7")]))));
    assert_eq!(allowed(Method::HEAD, "/api/prices"), "405 POST, OPTIONS");
}

#[test]
fn a_pattern_with_names_in_several_parts_gives_each() {
    let mut router = Router::default();
    router.add(Method::GET, "/:a/x/:b-:c/:d", answering(200));
    assert_eq!(found(&router, Method::GET, "/1/x/2-3/4"), Some((200, named(&[("a", "1"), ("b", "2"), ("c", "3"), ("d", "4")]))));
    assert_eq!(found(&router, Method::GET, "/1/x/2-3-4/5"), Some((200, named(&[("a", "1"), ("b", "2"), ("c", "3-4"), ("d", "5")]))));
    assert!(matches!(router.find(&Method::GET, "/1/x/23/4"), Found::Nowhere));
    assert!(matches!(router.find(&Method::GET, "/1/y/2-3/4"), Found::Nowhere));
    // A path too long for its places to be written down is no path of a route
    let long = format!("/{}/x/2-3/4", "a".repeat(70_000));
    assert!(matches!(router.find(&Method::GET, &long), Found::Nowhere));
}

#[test]
#[should_panic(expected = "has a route already")]
fn a_route_added_twice_is_a_fault_of_the_code() {
    let mut router = routes();
    router.add(Method::GET, "/health", answering(200));
}

#[test]
#[should_panic(expected = "does not start with a slash")]
fn a_pattern_that_is_no_path_is_a_fault_of_the_code() {
    Router::default().add(Method::GET, "health", answering(200));
}
