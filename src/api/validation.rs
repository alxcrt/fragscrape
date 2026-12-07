//! Rules that say what a request's input must be, and read it into typed values: what
//! zod's schemas were to the routes of the TypeScript.
//!
//! A rule ([`Rule`]) reads an [`Input`] (a value of the JSON body, of the query or of the
//! path) and gives the value a route works with, or says what is wrong with it. Rules are
//! plain values, made where they are used; making one costs nothing.
//!
//! ```ignore
//! let found = validate::query(&request, object(|o| {
//!     // Read every field before the first `?`, so that all faults are told at once
//!     let q = o.field("q", text().trim().min_or(1, "q is required").max(100));
//!     let limit = o.field("limit", positive_int_param("limit").max(50).default(8));
//!     let brand = o.field("brand", optional(text().trim().min(1).max(100)));
//!     Some((q?, limit?, brand?))
//! }))?;
//! ```
//!
//! | zod | here |
//! |---|---|
//! | `z.string().trim().toLowerCase().min(1, 'msg').max(100)` | `text().trim().lower().min_or(1, "msg").max(100)` |
//! | `z.string().regex(/^[A-Za-z]{3}$/, 'msg')` | `text().matching(\|s\| ..., "msg")` |
//! | `z.number().min(0.5).max(2000)`, `.int().positive()` | `number().min(0.5).max(2000.0)`, `.int().positive()` |
//! | `z.array(rule).min(1).max(20)` | `list(rule).min(1).max(20)` |
//! | `z.enum(['a', 'b'], 'msg')` | `one_of(&["a", "b"]).message("msg")` |
//! | `rule.optional()`, `.optional().default(x)` | `optional(rule)`, `optional(rule).or(x)` |
//! | `z.object({ a: ruleA })` | `object(\|o\| o.field("a", rule_a))` |
//! | `z.union([a, b])` | `union((a, b))` |
//! | `.transform(f)`, a transform that throws | `.map(f)`, `.try_map(f)` |
//! | `.refine(f, 'msg')`, `.pipe(rule)` | `.refine(f, "msg")`, `.pipe(rule)` |
//! | `positiveIntParam('limit', { max: 50, default: 8 })` | `positive_int_param("limit").max(50).default(8)` |
//!
//! The faults are worded as zod 4 words them, and behave as its issues do: a fault of the
//! kind of a value (a number where a text belongs) stops the reading of that value; a
//! fault of the value itself (too long, too small) does not, so every such fault is told;
//! and a rule that refuses in its own words (`try_map`) is the whole answer, alone.

use std::borrow::Cow;

use serde_json::Value;

use crate::http::Input;
use crate::js;

/// One step of the way to a value inside an input
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Key {
    /// The field of this name
    Name(&'static str),
    /// The element at this place of a list
    Index(usize),
}

/// Something wrong with an input.
#[derive(Debug, Clone, PartialEq)]
pub struct Issue {
    /// Where, from the place the reading began
    pub path: Vec<Key>,
    /// What is wrong, in zod's words ("Too small: expected number to be >=1") or the rule's own
    pub message: Cow<'static, str>,
    /// A fault of the value (too long, too small) and not of its kind
    pub soft: bool,
    /// For an input that fits none of several shapes: what each shape finds wrong with it
    pub shapes: Vec<Vec<Issue>>,
}

/// What a reading has found wrong so far.
#[derive(Debug, Default)]
pub struct Cx {
    /// The faults, in the order they were found
    pub issues: Vec<Issue>,
    /// What a rule said that refuses in its own words: the whole answer, whatever else is wrong
    pub thrown: Option<String>,
}

impl Cx {
    /// Note a fault of the kind of the value at `at`.
    pub fn hard(&mut self, at: At<'_>, message: impl Into<Cow<'static, str>>) {
        self.issues.push(Issue { path: at.path(), message: message.into(), soft: false, shapes: Vec::new() });
    }

    /// Note a fault of the value at `at`, which was read all the same.
    pub fn soft(&mut self, at: At<'_>, message: impl Into<Cow<'static, str>>) {
        self.issues.push(Issue { path: at.path(), message: message.into(), soft: true, shapes: Vec::new() });
    }

    /// Note that a value is of the wrong kind.
    fn expected(&mut self, at: At<'_>, kind: &str, input: &Input<'_>) {
        self.hard(at, format!("Invalid input: expected {kind}, received {}", input.kind().name()));
    }
}

/// Where in the input a rule is reading: the way there, kept on the stack.
#[derive(Debug, Clone, Copy)]
pub struct At<'p> {
    parent: Option<&'p At<'p>>,
    key: Option<Key>,
}

impl<'p> At<'p> {
    /// The input itself
    pub const ROOT: At<'static> = At { parent: None, key: None };

    /// The field `name` of the value here.
    pub const fn field(&'p self, name: &'static str) -> At<'p> {
        At { parent: Some(self), key: Some(Key::Name(name)) }
    }

    /// The element `index` of the list here.
    pub const fn index(&'p self, index: usize) -> At<'p> {
        At { parent: Some(self), key: Some(Key::Index(index)) }
    }

    /// The way here from the root.
    pub fn path(&self) -> Vec<Key> {
        let mut path = self.parent.map_or_else(Vec::new, At::path);
        path.extend(self.key);
        path
    }
}

/// What an input must be, and the value it is read into.
pub trait Rule {
    type Out;

    /// The value of `input`, which lies at `at`; `None` when something is wrong with it,
    /// which is then noted in `cx`.
    fn read(&self, input: &Input<'_>, at: At<'_>, cx: &mut Cx) -> Option<Self::Out>;

    /// The value changed by `f` (`.transform(f)`).
    fn map<T, F: Fn(Self::Out) -> T>(self, f: F) -> Map<Self, F>
    where
        Self: Sized,
    {
        Map(self, f)
    }

    /// The value changed by `f`, which may refuse it in words of its own: these are then
    /// the whole answer to the request (a `.transform()` that throws).
    fn try_map<T, F: Fn(Self::Out) -> Result<T, String>>(self, f: F) -> TryMap<Self, F>
    where
        Self: Sized,
    {
        TryMap(self, f)
    }

    /// The value, when `holds` says yes to it; otherwise the fault `message` (`.refine(f, message)`).
    fn refine<F: Fn(&Self::Out) -> bool>(self, holds: F, message: &'static str) -> Refine<Self, F>
    where
        Self: Sized,
    {
        Refine(self, holds, message)
    }

    /// The value read once more, by `next` (`.pipe(next)`).
    fn pipe<R: Rule>(self, next: R) -> Pipe<Self, R>
    where
        Self: Sized,
        Self::Out: IntoInput,
    {
        Pipe(self, next)
    }
}

impl<R: Rule + ?Sized> Rule for &R {
    type Out = R::Out;

    fn read(&self, input: &Input<'_>, at: At<'_>, cx: &mut Cx) -> Option<Self::Out> {
        (**self).read(input, at, cx)
    }
}

/// See [`Rule::map`].
#[derive(Debug, Clone, Copy)]
pub struct Map<R, F>(R, F);

impl<R: Rule, T, F: Fn(R::Out) -> T> Rule for Map<R, F> {
    type Out = T;

    fn read(&self, input: &Input<'_>, at: At<'_>, cx: &mut Cx) -> Option<T> {
        self.0.read(input, at, cx).map(&self.1)
    }
}

/// See [`Rule::try_map`].
#[derive(Debug, Clone, Copy)]
pub struct TryMap<R, F>(R, F);

impl<R: Rule, T, F: Fn(R::Out) -> Result<T, String>> Rule for TryMap<R, F> {
    type Out = T;

    fn read(&self, input: &Input<'_>, at: At<'_>, cx: &mut Cx) -> Option<T> {
        match (self.1)(self.0.read(input, at, cx)?) {
            Ok(value) => Some(value),
            Err(refusal) => {
                cx.thrown.get_or_insert(refusal);
                None
            }
        }
    }
}

/// See [`Rule::refine`].
#[derive(Debug, Clone, Copy)]
pub struct Refine<R, F>(R, F, &'static str);

impl<R: Rule, F: Fn(&R::Out) -> bool> Rule for Refine<R, F> {
    type Out = R::Out;

    fn read(&self, input: &Input<'_>, at: At<'_>, cx: &mut Cx) -> Option<R::Out> {
        let value = self.0.read(input, at, cx)?;
        if (self.1)(&value) {
            return Some(value);
        }
        cx.soft(at, self.2);
        None
    }
}

/// A value a rule has read, as input for the next ([`Rule::pipe`]).
pub trait IntoInput {
    fn into_input(self) -> Input<'static>;
}

impl IntoInput for String {
    fn into_input(self) -> Input<'static> {
        Input::Text(Cow::Owned(self))
    }
}

impl IntoInput for Vec<String> {
    fn into_input(self) -> Input<'static> {
        Input::Json(Cow::Owned(Value::Array(self.into_iter().map(Value::String).collect())))
    }
}

impl IntoInput for Value {
    fn into_input(self) -> Input<'static> {
        Input::Json(Cow::Owned(self))
    }
}

impl<T: IntoInput> IntoInput for Option<T> {
    fn into_input(self) -> Input<'static> {
        self.map_or(Input::Absent, T::into_input)
    }
}

/// See [`Rule::pipe`].
#[derive(Debug, Clone, Copy)]
pub struct Pipe<A, B>(A, B);

impl<A: Rule, B: Rule> Rule for Pipe<A, B>
where
    A::Out: IntoInput,
{
    type Out = B::Out;

    fn read(&self, input: &Input<'_>, at: At<'_>, cx: &mut Cx) -> Option<B::Out> {
        let first = self.0.read(input, at, cx)?;
        self.1.read(&first.into_input(), at, cx)
    }
}

/// A text ([`text`]).
#[derive(Debug, Clone, Copy)]
pub struct Text {
    trim: bool,
    lower: bool,
    min: Option<(usize, Option<&'static str>)>,
    max: Option<usize>,
    form: Option<(fn(&str) -> bool, &'static str)>,
}

/// A text (`z.string()`).
pub const fn text() -> Text {
    Text { trim: false, lower: false, min: None, max: None, form: None }
}

impl Text {
    /// Without the white space around it, before anything is checked (`.trim()`).
    pub const fn trim(mut self) -> Self {
        self.trim = true;
        self
    }

    /// In lower case (`.toLowerCase()`).
    pub const fn lower(mut self) -> Self {
        self.lower = true;
        self
    }

    /// At least `min` characters long (`.min(min)`).
    pub const fn min(mut self, min: usize) -> Self {
        self.min = Some((min, None));
        self
    }

    /// At least `min` characters long, a shorter one being told `message` (`.min(min, message)`).
    pub const fn min_or(mut self, min: usize, message: &'static str) -> Self {
        self.min = Some((min, Some(message)));
        self
    }

    /// At most `max` characters long (`.max(max)`).
    pub const fn max(mut self, max: usize) -> Self {
        self.max = Some(max);
        self
    }

    /// Of the form `form` says yes to, any other being told `message` (`.regex(form, message)`).
    pub const fn matching(mut self, form: fn(&str) -> bool, message: &'static str) -> Self {
        self.form = Some((form, message));
        self
    }
}

impl Rule for Text {
    type Out = String;

    fn read(&self, input: &Input<'_>, at: At<'_>, cx: &mut Cx) -> Option<String> {
        let Some(sent) = input.as_str() else {
            cx.expected(at, "string", input);
            return None;
        };
        let mut text = Cow::Borrowed(if self.trim { js::trim(sent) } else { sent });
        if self.lower && !text.bytes().all(|b| b.is_ascii() && !b.is_ascii_uppercase()) {
            text = Cow::Owned(text.to_lowercase());
        }
        let faults = cx.issues.len();
        if self.min.is_some() || self.max.is_some() {
            // zod counts characters, not the units a JavaScript string is made of
            let length = if text.is_ascii() { text.len() } else { text.chars().count() };
            match self.min {
                Some((min, message)) if length < min => {
                    cx.soft(at, message.map_or_else(|| Cow::Owned(format!("Too small: expected string to have >={min} characters")), Cow::Borrowed))
                }
                _ => {}
            }
            match self.max {
                Some(max) if length > max => cx.soft(at, format!("Too big: expected string to have <={max} characters")),
                _ => {}
            }
        }
        match self.form {
            Some((form, message)) if !form(&text) => cx.soft(at, message),
            _ => {}
        }
        (cx.issues.len() == faults).then(|| text.into_owned())
    }
}

/// A number ([`number`]).
#[derive(Debug, Clone, Copy)]
pub struct Number {
    /// The least it may be, and whether it may be just that
    min: Option<(f64, bool)>,
    max: Option<f64>,
}

/// A number (`z.number()`): of a JSON body, that is; a text is none, whatever it reads as.
pub const fn number() -> Number {
    Number { min: None, max: None }
}

impl Number {
    /// At least `min` (`.min(min)`).
    pub const fn min(mut self, min: f64) -> Self {
        self.min = Some((min, true));
        self
    }

    /// At most `max` (`.max(max)`).
    pub const fn max(mut self, max: f64) -> Self {
        self.max = Some(max);
        self
    }

    /// More than nothing (`.positive()`).
    pub const fn positive(mut self) -> Self {
        self.min = Some((0.0, false));
        self
    }

    /// A whole number (`.int()`).
    pub const fn int(self) -> Int {
        Int(self)
    }

    /// The faults of `value` against the bounds.
    fn bounds(&self, value: f64, at: At<'_>, cx: &mut Cx) {
        match self.min {
            Some((min, true)) if value < min => cx.soft(at, format!("Too small: expected number to be >={}", js::number_to_string(min))),
            Some((min, false)) if value <= min => cx.soft(at, format!("Too small: expected number to be >{}", js::number_to_string(min))),
            _ => {}
        }
        match self.max {
            Some(max) if value > max => cx.soft(at, format!("Too big: expected number to be <={}", js::number_to_string(max))),
            _ => {}
        }
    }
}

impl Rule for Number {
    type Out = f64;

    fn read(&self, input: &Input<'_>, at: At<'_>, cx: &mut Cx) -> Option<f64> {
        let Some(value) = input.as_f64() else {
            cx.expected(at, "number", input);
            return None;
        };
        let faults = cx.issues.len();
        self.bounds(value, at, cx);
        (cx.issues.len() == faults).then_some(value)
    }
}

/// A whole number ([`Number::int`]).
#[derive(Debug, Clone, Copy)]
pub struct Int(Number);

/// The largest whole number a float holds exactly (`Number.MAX_SAFE_INTEGER`)
const MAX_SAFE_INTEGER: f64 = 9_007_199_254_740_991.0;

impl Int {
    /// At least `min` (`.min(min)`).
    pub const fn min(self, min: i64) -> Self {
        Self(self.0.min(min as f64))
    }

    /// At most `max` (`.max(max)`).
    pub const fn max(self, max: i64) -> Self {
        Self(self.0.max(max as f64))
    }

    /// More than nothing (`.positive()`).
    pub const fn positive(self) -> Self {
        Self(self.0.positive())
    }
}

impl Rule for Int {
    type Out = i64;

    fn read(&self, input: &Input<'_>, at: At<'_>, cx: &mut Cx) -> Option<i64> {
        let Some(value) = input.as_f64() else {
            cx.expected(at, "number", input);
            return None;
        };
        if value.fract() != 0.0 {
            cx.hard(at, "Invalid input: expected int, received number");
            return None;
        }
        let faults = cx.issues.len();
        if value > MAX_SAFE_INTEGER {
            cx.soft(at, "Too big: expected int to be <=9007199254740991");
        } else if value < -MAX_SAFE_INTEGER {
            cx.soft(at, "Too small: expected int to be >=-9007199254740991");
        }
        self.0.bounds(value, at, cx);
        // Within the safe range, the float is the whole number
        (cx.issues.len() == faults).then_some(value as i64)
    }
}

/// A list ([`list`]).
#[derive(Debug, Clone, Copy)]
pub struct List<R> {
    each: R,
    min: Option<usize>,
    max: Option<usize>,
}

/// A list whose elements each fit `each` (`z.array(each)`).
pub const fn list<R: Rule>(each: R) -> List<R> {
    List { each, min: None, max: None }
}

impl<R> List<R> {
    /// Of at least `min` elements (`.min(min)`).
    pub const fn min(mut self, min: usize) -> Self {
        self.min = Some(min);
        self
    }

    /// Of at most `max` elements (`.max(max)`); the elements of a longer one are not read.
    pub const fn max(mut self, max: usize) -> Self {
        self.max = Some(max);
        self
    }
}

impl<R: Rule> Rule for List<R> {
    type Out = Vec<R::Out>;

    fn read(&self, input: &Input<'_>, at: At<'_>, cx: &mut Cx) -> Option<Vec<R::Out>> {
        let Some(elements) = input.elements() else {
            cx.expected(at, "array", input);
            return None;
        };
        let length = elements.len();
        match self.max {
            Some(max) if length > max => {
                cx.hard(at, format!("Too big: expected array to have <={max} items"));
                return None;
            }
            _ => {}
        }
        let faults = cx.issues.len();
        let mut read = Vec::with_capacity(length);
        for (index, element) in elements.enumerate() {
            read.extend(self.each.read(&element, at.index(index), cx));
        }
        match self.min {
            Some(min) if length < min => cx.soft(at, format!("Too small: expected array to have >={min} items")),
            _ => {}
        }
        (cx.issues.len() == faults && cx.thrown.is_none() && read.len() == length).then_some(read)
    }
}

/// One of a few words ([`one_of`]).
#[derive(Debug, Clone, Copy)]
pub struct OneOf {
    options: &'static [&'static str],
    message: Option<&'static str>,
}

/// One of `options` (`z.enum(options)`).
pub const fn one_of(options: &'static [&'static str]) -> OneOf {
    OneOf { options, message: None }
}

impl OneOf {
    /// Anything else being told `message` (`z.enum(options, message)`).
    pub const fn message(mut self, message: &'static str) -> Self {
        self.message = Some(message);
        self
    }
}

impl Rule for OneOf {
    type Out = &'static str;

    fn read(&self, input: &Input<'_>, at: At<'_>, cx: &mut Cx) -> Option<&'static str> {
        if let Some(option) = input.as_str().and_then(|sent| self.options.iter().find(|option| **option == sent)) {
            return Some(option);
        }
        cx.hard(
            at,
            match (self.message, self.options) {
                (Some(message), _) => Cow::Borrowed(message),
                (None, [only]) => Cow::Owned(format!("Invalid input: expected \"{only}\"")),
                (None, options) => Cow::Owned(format!(
                    "Invalid option: expected one of {}",
                    options.iter().map(|option| format!("\"{option}\"")).collect::<Vec<_>>().join("|")
                )),
            },
        );
        None
    }
}

/// See [`optional`].
#[derive(Debug, Clone, Copy)]
pub struct Optional<R>(R);

/// What `rule` reads, or nothing when nothing was sent (`rule.optional()`).
pub const fn optional<R: Rule>(rule: R) -> Optional<R> {
    Optional(rule)
}

impl<R: Rule> Optional<R> {
    /// `default` when nothing was sent (`.optional().default(default)`).
    pub fn or(self, default: R::Out) -> OrDefault<R>
    where
        R::Out: Clone,
    {
        OrDefault(self.0, default)
    }
}

impl<R: Rule> Rule for Optional<R> {
    type Out = Option<R::Out>;

    fn read(&self, input: &Input<'_>, at: At<'_>, cx: &mut Cx) -> Option<Option<R::Out>> {
        if input.is_absent() {
            return Some(None);
        }
        self.0.read(input, at, cx).map(Some)
    }
}

/// See [`Optional::or`].
pub struct OrDefault<R: Rule>(R, R::Out);

impl<R: Rule> Rule for OrDefault<R>
where
    R::Out: Clone,
{
    type Out = R::Out;

    fn read(&self, input: &Input<'_>, at: At<'_>, cx: &mut Cx) -> Option<R::Out> {
        if input.is_absent() {
            return Some(self.1.clone());
        }
        self.0.read(input, at, cx)
    }
}

/// See [`object`].
#[derive(Debug, Clone, Copy)]
pub struct Object<F>(F);

/// An object, whose fields `read` reads one by one; what it is not asked for is left out
/// (`z.object({ ... })`). `read` should ask for every field before it gives up on one
/// (`?`), so that every fault is told.
pub const fn object<T, F: Fn(&mut Fields<'_>) -> Option<T>>(read: F) -> Object<F> {
    Object(read)
}

/// The fields of an object that is being read.
pub struct Fields<'f> {
    input: &'f Input<'f>,
    at: At<'f>,
    cx: &'f mut Cx,
}

impl Fields<'_> {
    /// What `rule` reads under `name`; `None` when it finds a fault, which is noted.
    pub fn field<R: Rule>(&mut self, name: &'static str, rule: R) -> Option<R::Out> {
        rule.read(&self.input.field(name), self.at.field(name), self.cx)
    }
}

impl<T, F: Fn(&mut Fields<'_>) -> Option<T>> Rule for Object<F> {
    type Out = T;

    fn read(&self, input: &Input<'_>, at: At<'_>, cx: &mut Cx) -> Option<T> {
        if !input.is_object() {
            cx.expected(at, "object", input);
            return None;
        }
        let faults = cx.issues.len();
        let read = (self.0)(&mut Fields { input, at, cx });
        if cx.issues.len() == faults && cx.thrown.is_none() { read } else { None }
    }
}

/// See [`union`].
#[derive(Debug, Clone, Copy)]
pub struct Union<S>(S);

/// An input that may take one of several shapes: the first of `shapes` (a pair or a
/// triple of rules) that reads it (`z.union([a, b])`).
pub const fn union<S>(shapes: S) -> Union<S> {
    Union(shapes)
}

/// Read `input` as one shape. What the shape finds wrong is kept apart, in `found`.
fn shape<R: Rule>(rule: &R, input: &Input<'_>, cx: &mut Cx, found: &mut Vec<Vec<Issue>>) -> Option<R::Out> {
    if cx.thrown.is_some() {
        return None;
    }
    let mut own = Cx::default();
    let read = rule.read(input, At::ROOT, &mut own);
    if own.thrown.is_some() {
        cx.thrown = own.thrown;
        return None;
    }
    if own.issues.is_empty() && read.is_some() {
        return read;
    }
    found.push(own.issues);
    None
}

/// No shape read the input: what is wrong with it.
fn no_shape(mut found: Vec<Vec<Issue>>, at: At<'_>, cx: &mut Cx) {
    if cx.thrown.is_some() {
        return;
    }
    // One shape alone has the kind of every value right: that one was meant
    let mut meant = found.iter().enumerate().filter(|(_, issues)| issues.iter().all(|issue| issue.soft)).map(|(index, _)| index);
    if let (Some(only), None) = (meant.next(), meant.next()) {
        let base = at.path();
        cx.issues.extend(found.swap_remove(only).into_iter().map(|mut issue| {
            issue.path.splice(0..0, base.iter().copied());
            issue
        }));
        return;
    }
    cx.issues.push(Issue { path: at.path(), message: Cow::Borrowed("Invalid input"), soft: false, shapes: found });
}

impl<A: Rule, B: Rule<Out = A::Out>> Rule for Union<(A, B)> {
    type Out = A::Out;

    fn read(&self, input: &Input<'_>, at: At<'_>, cx: &mut Cx) -> Option<A::Out> {
        let mut found = Vec::new();
        let read = shape(&self.0.0, input, cx, &mut found).or_else(|| shape(&self.0.1, input, cx, &mut found));
        if read.is_none() {
            no_shape(found, at, cx);
        }
        read
    }
}

impl<A: Rule, B: Rule<Out = A::Out>, C: Rule<Out = A::Out>> Rule for Union<(A, B, C)> {
    type Out = A::Out;

    fn read(&self, input: &Input<'_>, at: At<'_>, cx: &mut Cx) -> Option<A::Out> {
        let mut found = Vec::new();
        let read =
            shape(&self.0.0, input, cx, &mut found).or_else(|| shape(&self.0.1, input, cx, &mut found)).or_else(|| shape(&self.0.2, input, cx, &mut found));
        if read.is_none() {
            no_shape(found, at, cx);
        }
        read
    }
}

/// See [`positive_int_param`].
#[derive(Debug, Clone, Copy)]
pub struct PositiveInt {
    label: &'static str,
    min: i64,
    max: Option<i64>,
    default: Option<i64>,
}

/// A whole number written as text, in the query or in the path: at least 1, unless
/// [`PositiveInt::min`] says otherwise. It is read as `parseInt` reads ("12abc" is 12).
/// A number out of bounds refuses the request in words of its own: "Invalid `label`", or,
/// when there is a default, "`label` must be between `min` and `max`".
pub const fn positive_int_param(label: &'static str) -> PositiveInt {
    PositiveInt { label, min: 1, max: None, default: None }
}

impl PositiveInt {
    /// The least it may be (1 unless said otherwise).
    pub const fn min(mut self, min: i64) -> Self {
        self.min = min;
        self
    }

    /// The most it may be.
    pub const fn max(mut self, max: i64) -> Self {
        self.max = Some(max);
        self
    }

    /// What it is when nothing, or an empty text, was sent.
    pub const fn default(mut self, default: i64) -> Self {
        self.default = Some(default);
        self
    }
}

impl Rule for PositiveInt {
    type Out = i64;

    fn read(&self, input: &Input<'_>, at: At<'_>, cx: &mut Cx) -> Option<i64> {
        let sent = match (input.as_str(), self.default) {
            (None, Some(default)) if input.is_absent() => return Some(default),
            (Some(""), Some(default)) => return Some(default),
            (Some(sent), _) => sent,
            (None, _) => {
                cx.expected(at, "string", input);
                return None;
            }
        };
        match js::parse_int(sent) {
            Some(num) if num >= self.min && self.max.is_none_or(|max| num <= max) => Some(num),
            _ => {
                cx.thrown.get_or_insert(match self.default {
                    Some(_) => format!("{} must be between {} and {}", self.label, self.min, self.max.map_or_else(|| "∞".to_owned(), |max| max.to_string())),
                    None => format!("Invalid {}", self.label),
                });
                None
            }
        }
    }
}

#[cfg(test)]
#[path = "validation_test.rs"]
mod tests;
