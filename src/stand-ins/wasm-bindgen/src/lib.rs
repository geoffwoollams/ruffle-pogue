//! JavaScript's values, for code that was written for a browser and runs without one. Nothing here reaches anything outside
//! of the program: a page's functions aren't there (`Absent`), and an object is only what was put in it.

use std::any::Any;
use std::cell::RefCell;
use std::fmt;
use std::rc::Rc;

pub use wasm_bindgen_macro::wasm_bindgen;

pub mod prelude {
    pub use crate::closure::Closure;
    pub use crate::{JsCast, JsValue, wasm_bindgen};
}

#[derive(Clone)]
pub enum Value {
    Undefined,
    Null,
    Bool(bool),
    Number(f64),
    String(Rc<str>),
    Object(Rc<Thing>),
}

/// An object: what kind it is, its properties and items, and what it is for this program
pub struct Thing {
    pub kinds: &'static [&'static str],
    pub properties: RefCell<Vec<(String, JsValue)>>,
    pub items: RefCell<Vec<JsValue>>,
    pub native: Option<Rc<dyn Any>>,
}

#[repr(transparent)]
#[derive(Clone)]
pub struct JsValue(pub Value);

impl JsValue {
    pub const UNDEFINED: JsValue = JsValue(Value::Undefined);
    pub const NULL: JsValue = JsValue(Value::Null);
    pub const TRUE: JsValue = JsValue(Value::Bool(true));
    pub const FALSE: JsValue = JsValue(Value::Bool(false));

    pub fn from_str(text: &str) -> Self {
        Self(Value::String(text.into()))
    }
    pub fn from_f64(number: f64) -> Self {
        Self(Value::Number(number))
    }
    pub fn from_bool(on: bool) -> Self {
        Self(Value::Bool(on))
    }
    pub fn undefined() -> Self {
        Self::UNDEFINED
    }
    pub fn null() -> Self {
        Self::NULL
    }
    pub fn object(kinds: &'static [&'static str], native: Option<Rc<dyn Any>>) -> Self {
        Self(Value::Object(Rc::new(Thing { kinds, properties: RefCell::default(), items: RefCell::default(), native })))
    }
    pub fn thing(&self) -> Option<&Rc<Thing>> {
        match &self.0 {
            Value::Object(thing) => Some(thing),
            _ => None,
        }
    }
    pub fn native<T: 'static>(&self) -> Option<&T> {
        self.thing()?.native.as_deref()?.downcast_ref()
    }
    pub fn is_kind(&self, kind: &str) -> bool {
        self.thing().is_some_and(|t| t.kinds.contains(&kind))
    }
    pub fn as_string(&self) -> Option<String> {
        match &self.0 {
            Value::String(text) => Some(text.to_string()),
            _ => None,
        }
    }
    pub fn as_f64(&self) -> Option<f64> {
        match self.0 {
            Value::Number(number) => Some(number),
            _ => None,
        }
    }
    pub fn as_bool(&self) -> Option<bool> {
        match self.0 {
            Value::Bool(on) => Some(on),
            _ => None,
        }
    }
    pub fn is_undefined(&self) -> bool {
        matches!(self.0, Value::Undefined)
    }
    pub fn is_null(&self) -> bool {
        matches!(self.0, Value::Null)
    }
    pub fn is_string(&self) -> bool {
        matches!(self.0, Value::String(_))
    }
    pub fn is_object(&self) -> bool {
        matches!(self.0, Value::Object(_))
    }
    pub fn is_function(&self) -> bool {
        self.is_kind("Function")
    }
    pub fn is_truthy(&self) -> bool {
        match &self.0 {
            Value::Undefined | Value::Null => false,
            Value::Bool(on) => *on,
            Value::Number(number) => *number != 0.0 && !number.is_nan(),
            Value::String(text) => !text.is_empty(),
            Value::Object(_) => true,
        }
    }
    pub fn is_falsy(&self) -> bool {
        !self.is_truthy()
    }
    pub fn property(&self, name: &str) -> JsValue {
        let found = self.thing().and_then(|t| t.properties.borrow().iter().find(|(n, _)| n == name).map(|(_, v)| v.clone()));
        found.unwrap_or(Self::UNDEFINED)
    }
    pub fn set_property(&self, name: &str, value: JsValue) -> bool {
        let Some(thing) = self.thing() else { return false };
        let mut properties = thing.properties.borrow_mut();
        match properties.iter_mut().find(|(n, _)| n == name) {
            Some((_, old)) => *old = value,
            None => properties.push((name.into(), value)),
        }
        true
    }
    /// As JavaScript writes it
    pub fn text(&self) -> String {
        match &self.0 {
            Value::Undefined => "undefined".into(),
            Value::Null => "null".into(),
            Value::Bool(on) => on.to_string(),
            Value::Number(number) => number.to_string(),
            Value::String(text) => text.to_string(),
            Value::Object(thing) => format!("[object {}]", thing.kinds.first().unwrap_or(&"Object")),
        }
    }
}

impl fmt::Debug for JsValue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "JsValue({})", self.text())
    }
}

impl PartialEq for JsValue {
    fn eq(&self, other: &Self) -> bool {
        match (&self.0, &other.0) {
            (Value::Undefined, Value::Undefined) | (Value::Null, Value::Null) => true,
            (Value::Bool(a), Value::Bool(b)) => a == b,
            (Value::Number(a), Value::Number(b)) => a == b,
            (Value::String(a), Value::String(b)) => a == b,
            (Value::Object(a), Value::Object(b)) => Rc::ptr_eq(a, b),
            _ => false,
        }
    }
}

impl PartialEq<str> for JsValue {
    fn eq(&self, other: &str) -> bool {
        matches!(&self.0, Value::String(text) if **text == *other)
    }
}

impl Default for JsValue {
    fn default() -> Self {
        Self::UNDEFINED
    }
}

impl AsRef<JsValue> for JsValue {
    fn as_ref(&self) -> &JsValue {
        self
    }
}

impl From<&str> for JsValue {
    fn from(text: &str) -> Self {
        Self::from_str(text)
    }
}
impl From<String> for JsValue {
    fn from(text: String) -> Self {
        Self::from_str(&text)
    }
}
impl From<&String> for JsValue {
    fn from(text: &String) -> Self {
        Self::from_str(text)
    }
}
impl From<bool> for JsValue {
    fn from(on: bool) -> Self {
        Self::from_bool(on)
    }
}
impl<T: Into<JsValue>> From<Option<T>> for JsValue {
    fn from(value: Option<T>) -> Self {
        value.map_or(Self::UNDEFINED, Into::into)
    }
}
macro_rules! numbers {
    ($($kind:ty)*) => {$(
        impl From<$kind> for JsValue {
            fn from(number: $kind) -> Self {
                Self::from_f64(number as f64)
            }
        }
    )*};
}
numbers!(i8 i16 i32 i64 u8 u16 u32 u64 isize usize f32 f64);

/// An object seen as one of its kinds
pub trait JsCast: AsRef<JsValue> + Into<JsValue> + Sized {
    fn instanceof(value: &JsValue) -> bool;
    fn unchecked_from_js(value: JsValue) -> Self;
    fn unchecked_from_js_ref(value: &JsValue) -> &Self;

    fn is_instance_of<T: JsCast>(&self) -> bool {
        T::instanceof(self.as_ref())
    }
    fn has_type<T: JsCast>(&self) -> bool {
        T::instanceof(self.as_ref())
    }
    fn dyn_into<T: JsCast>(self) -> Result<T, Self> {
        if self.is_instance_of::<T>() { Ok(T::unchecked_from_js(self.into())) } else { Err(self) }
    }
    fn dyn_ref<T: JsCast>(&self) -> Option<&T> {
        self.is_instance_of::<T>().then(|| T::unchecked_from_js_ref(self.as_ref()))
    }
    fn unchecked_into<T: JsCast>(self) -> T {
        T::unchecked_from_js(self.into())
    }
    fn unchecked_ref<T: JsCast>(&self) -> &T {
        T::unchecked_from_js_ref(self.as_ref())
    }
}

impl JsCast for JsValue {
    fn instanceof(_: &JsValue) -> bool {
        true
    }
    fn unchecked_from_js(value: JsValue) -> Self {
        value
    }
    fn unchecked_from_js_ref(value: &JsValue) -> &Self {
        value
    }
}

/// Makes a kind of object: its name, what it is besides, and what it is used as
#[macro_export]
macro_rules! class {
    ($(#[$about:meta])* $name:ident: $parent:ty $(, $kind:literal)*) => {
        $(#[$about])*
        #[repr(transparent)]
        #[derive(Clone, Debug, PartialEq)]
        pub struct $name($crate::JsValue);

        impl $name {
            #[allow(dead_code)]
            pub const KINDS: &'static [&'static str] = &[stringify!($name) $(, $kind)*];
            #[allow(dead_code)]
            pub fn make(native: impl std::any::Any) -> Self {
                Self($crate::JsValue::object(Self::KINDS, Some(std::rc::Rc::new(native))))
            }
        }
        impl $crate::JsCast for $name {
            fn instanceof(value: &$crate::JsValue) -> bool {
                value.is_kind(stringify!($name))
            }
            fn unchecked_from_js(value: $crate::JsValue) -> Self {
                Self(value)
            }
            fn unchecked_from_js_ref(value: &$crate::JsValue) -> &Self {
                // (the same thing in memory: repr(transparent))
                unsafe { &*(value as *const $crate::JsValue as *const Self) }
            }
        }
        impl std::ops::Deref for $name {
            type Target = $parent;
            fn deref(&self) -> &$parent {
                <$parent as $crate::JsCast>::unchecked_from_js_ref(&self.0)
            }
        }
        impl AsRef<$crate::JsValue> for $name {
            fn as_ref(&self) -> &$crate::JsValue {
                &self.0
            }
        }
        impl From<$name> for $crate::JsValue {
            fn from(value: $name) -> Self {
                value.0
            }
        }
        impl From<&$name> for $crate::JsValue {
            fn from(value: &$name) -> Self {
                value.0.clone()
            }
        }
        impl From<$crate::JsValue> for $name {
            fn from(value: $crate::JsValue) -> Self {
                Self(value)
            }
        }
    };
}

pub struct Clamped<T>(pub T);

impl<T> std::ops::Deref for Clamped<T> {
    type Target = T;
    fn deref(&self) -> &T {
        &self.0
    }
}

/// What a page's function answers where there is no page
pub trait Absent {
    fn absent(name: &str) -> Self;
}
macro_rules! absent {
    ($($kind:ty)*) => {$(
        impl Absent for $kind {
            fn absent(_: &str) -> Self {
                Default::default()
            }
        }
    )*};
}
absent!(() bool i32 u32 f32 f64 String JsValue);
impl<T> Absent for Option<T> {
    fn absent(_: &str) -> Self {
        None
    }
}
impl<T> Absent for Vec<T> {
    fn absent(_: &str) -> Self {
        Vec::new()
    }
}
impl<T> Absent for Result<T, JsValue> {
    fn absent(name: &str) -> Self {
        Err(JsValue::from_str(&format!("there is no {name}")))
    }
}

pub type Callback = RefCell<Box<dyn FnMut(&[JsValue]) -> JsValue>>;

pub mod closure {
    use super::*;
    use std::marker::PhantomData;

    pub struct Closure<T: ?Sized> {
        function: JsValue,
        kind: PhantomData<Box<T>>,
    }

    pub trait IntoWasmClosure<T: ?Sized> {
        fn callback(self) -> Box<dyn FnMut(&[JsValue]) -> JsValue>;
    }
    impl<F: FnMut() + 'static> IntoWasmClosure<dyn FnMut()> for F {
        fn callback(mut self) -> Box<dyn FnMut(&[JsValue]) -> JsValue> {
            Box::new(move |_| {
                self();
                JsValue::UNDEFINED
            })
        }
    }
    impl<F: Fn() + 'static> IntoWasmClosure<dyn Fn()> for F {
        fn callback(self) -> Box<dyn FnMut(&[JsValue]) -> JsValue> {
            Box::new(move |_| {
                self();
                JsValue::UNDEFINED
            })
        }
    }
    impl<A: JsCast + 'static, F: FnMut(A) + 'static> IntoWasmClosure<dyn FnMut(A)> for F {
        fn callback(mut self) -> Box<dyn FnMut(&[JsValue]) -> JsValue> {
            Box::new(move |given| {
                self(A::unchecked_from_js(given.first().cloned().unwrap_or_default()));
                JsValue::UNDEFINED
            })
        }
    }

    impl<T: ?Sized> Closure<T> {
        pub fn new<F: IntoWasmClosure<T>>(function: F) -> Self {
            let callback: Callback = RefCell::new(function.callback());
            Self { function: JsValue::object(&["Function", "Object"], Some(Rc::new(callback))), kind: PhantomData }
        }
        pub fn forget(self) {}
        pub fn into_js_value(self) -> JsValue {
            self.function
        }
    }
    impl<A: JsCast + 'static> Closure<dyn FnMut(A)> {
        pub fn wrap(mut function: Box<dyn FnMut(A)>) -> Self {
            Self::new(move |a: A| function(a))
        }
    }
    impl<T: ?Sized> AsRef<JsValue> for Closure<T> {
        fn as_ref(&self) -> &JsValue {
            &self.function
        }
    }
}
