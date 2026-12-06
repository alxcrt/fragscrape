//! Reading a request's input by a rule ([`crate::api::validation`]), and saying what is
//! wrong with it when it does not fit.
//!
//! Where the TypeScript had `validate({ body, query, params })` before a route, the route
//! here begins with [`body`], [`query`] and [`params`], in that order (the order the
//! faults of a request with several are told in): each gives the values read, and with
//! `?` a refusal goes to the error handler.

use crate::api::validation::{At, Cx, Issue, Key, Rule};
use crate::errors::{Error, Result};
use crate::http::{Input, Request};

/// Whether `input` has nothing at `path` (`valueAt(input, path) === undefined`).
fn absent_at(input: &Input<'_>, path: &[Key]) -> bool {
    match path.split_first() {
        None => input.is_absent(),
        Some((Key::Name(name), rest)) => absent_at(&input.field(name), rest),
        Some((Key::Index(index), rest)) => absent_at(&input.element(*index), rest),
    }
}

fn written(path: &[Key]) -> String {
    let steps: Vec<String> = path
        .iter()
        .map(|key| match key {
            Key::Name(name) => (*name).to_owned(),
            Key::Index(index) => index.to_string(),
        })
        .collect();
    steps.join(".")
}

/// What is wrong with an input, one line per fault ("limit: Too small: expected number to be >=1").
///
/// An input that may take one of several shapes fails as a whole, with nothing to act on
/// ("Invalid input"). The shape that came nearest says what is wrong instead: the one
/// missing the fewest fields, then the one with the fewest faults. When two shapes are as
/// near, none was meant more than the other and the fault stays the whole's.
pub fn faults(issues: &[Issue], input: &Input<'_>) -> Vec<String> {
    let mut said = Vec::with_capacity(issues.len());
    faults_under(issues, input, &[], &mut said);
    said
}

fn faults_under(issues: &[Issue], input: &Input<'_>, base: &[Key], said: &mut Vec<String>) {
    for issue in issues {
        let path = [base, &issue.path].concat();
        if !issue.shapes.is_empty() {
            let mut shapes: Vec<(usize, &Vec<Issue>)> =
                issue.shapes.iter().map(|shape| (shape.iter().filter(|fault| absent_at(input, &[&path[..], &fault.path].concat())).count(), shape)).collect();
            shapes.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.len().cmp(&b.1.len())));
            let (missing, nearest) = shapes[0];
            if shapes.get(1).is_none_or(|next| missing < next.0 || nearest.len() < next.1.len()) {
                faults_under(nearest, input, &path, said);
                continue;
            }
        }
        said.push(format!("{}: {}", written(&path), issue.message));
    }
}

/// What `schema` reads from `input`, or the refusal that says every fault in one message.
pub fn parsed<R: Rule>(schema: &R, input: &Input<'_>) -> Result<R::Out> {
    let mut cx = Cx::default();
    let read = schema.read(input, At::ROOT, &mut cx);
    // A schema's own transform refuses in words of its own ("limit must be between 1 and 50")
    if let Some(refusal) = cx.thrown {
        return Err(Error::validation(refusal));
    }
    match read {
        Some(read) if cx.issues.is_empty() => Ok(read),
        _ if cx.issues.is_empty() => Err(Error::validation(": Invalid input")),
        _ => Err(Error::validation(faults(&cx.issues, input).join(", "))),
    }
}

/// The request's body, read by `schema` (`validate({ body: schema })`).
pub fn body<R: Rule>(req: &Request, schema: R) -> Result<R::Out> {
    parsed(&schema, &Input::json(req.body()))
}

/// The request's query, read by `schema` (`validate({ query: schema })`).
pub fn query<R: Rule>(req: &Request, schema: R) -> Result<R::Out> {
    parsed(&schema, &Input::Query(req.query()))
}

/// The parameters of the request's path, read by `schema` (`validate({ params: schema })`).
pub fn params<R: Rule>(req: &Request, schema: R) -> Result<R::Out> {
    parsed(&schema, &req.params())
}

#[cfg(test)]
#[path = "validate_test.rs"]
mod tests;
