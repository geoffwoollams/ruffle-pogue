//! JavaScript's own objects, as far as they are used, without JavaScript (see wasm-bindgen beside this).

use chrono::{Datelike, Local, TimeZone, Timelike};
use std::cell::RefCell;
use std::rc::Rc;
use std::task::Waker;
use wasm_bindgen::{Callback, JsCast, JsValue, Value, class};

class!(Object: JsValue);
class!(Array: Object, "Object");
class!(Map: Object, "Object");
class!(Function: Object, "Object");
class!(Promise: Object, "Object");
class!(Date: Object, "Object");
class!(ArrayBuffer: Object, "Object");
class!(JsString: JsValue);
class!(Error: Object, "Object");

fn missing<T>(what: &str) -> Result<T, JsValue> {
    Err(JsValue::from_str(what))
}

impl Object {
    #[allow(clippy::new_without_default)]
    pub fn new() -> Self {
        Self::make(())
    }
    fn pairs(&self) -> Vec<(String, JsValue)> {
        self.thing().map(|t| t.properties.borrow().clone()).unwrap_or_default()
    }
    pub fn keys(object: &Object) -> Array {
        object.pairs().into_iter().map(|(name, _)| JsValue::from(name)).collect()
    }
    pub fn values(object: &Object) -> Array {
        object.pairs().into_iter().map(|(_, value)| value).collect()
    }
    pub fn entries(object: &Object) -> Array {
        object.pairs().into_iter().map(|(name, value)| JsValue::from(Array::of2(&name.into(), &value))).collect()
    }
    pub fn from_entries(from: &JsValue) -> Result<Object, JsValue> {
        let object = Self::new();
        for (name, value) in Object::unchecked_from_js_ref(from).pairs() {
            object.set_property(&name, value);
        }
        Ok(object)
    }
}

impl Map {
    #[allow(clippy::new_without_default)]
    pub fn new() -> Self {
        Self::make(())
    }
    pub fn set(&self, name: &JsValue, value: &JsValue) -> Map {
        self.set_property(&name.text(), value.clone());
        self.clone()
    }
    pub fn get(&self, name: &JsValue) -> JsValue {
        self.property(&name.text())
    }
    pub fn to_object(&self) -> Object {
        self.clone().unchecked_into()
    }
}

impl Array {
    #[allow(clippy::new_without_default)]
    pub fn new() -> Self {
        Self::make(())
    }
    pub fn new_with_length(length: u32) -> Self {
        (0..length).map(|_| JsValue::UNDEFINED).collect()
    }
    fn all<T>(&self, with: impl FnOnce(&mut Vec<JsValue>) -> T) -> Option<T> {
        self.thing().map(|t| with(&mut t.items.borrow_mut()))
    }
    pub fn push(&self, value: &JsValue) -> u32 {
        self.all(|items| {
            items.push(value.clone());
            items.len() as u32
        })
        .unwrap_or(0)
    }
    pub fn length(&self) -> u32 {
        self.all(|items| items.len() as u32).unwrap_or(0)
    }
    pub fn get(&self, at: u32) -> JsValue {
        self.all(|items| items.get(at as usize).cloned()).flatten().unwrap_or_default()
    }
    pub fn set(&self, at: u32, value: JsValue) {
        self.all(|items| {
            if items.len() <= at as usize && at < 1 << 24 {
                items.resize(at as usize + 1, JsValue::UNDEFINED);
            }
            if let Some(item) = items.get_mut(at as usize) {
                *item = value;
            }
        });
    }
    pub fn iter(&self) -> std::vec::IntoIter<JsValue> {
        self.to_vec().into_iter()
    }
    pub fn to_vec(&self) -> Vec<JsValue> {
        self.all(|items| items.clone()).unwrap_or_default()
    }
    pub fn is_array(value: &JsValue) -> bool {
        Array::instanceof(value)
    }
    pub fn from(value: &JsValue) -> Array {
        if Array::is_array(value) { value.clone().unchecked_into() } else { Array::new() }
    }
    pub fn of1(a: &JsValue) -> Array {
        [a].into_iter().cloned().collect()
    }
    pub fn of2(a: &JsValue, b: &JsValue) -> Array {
        [a, b].into_iter().cloned().collect()
    }
    pub fn of3(a: &JsValue, b: &JsValue, c: &JsValue) -> Array {
        [a, b, c].into_iter().cloned().collect()
    }
}
impl<T: AsRef<JsValue>> FromIterator<T> for Array {
    fn from_iter<I: IntoIterator<Item = T>>(from: I) -> Self {
        let array = Array::new();
        array.all(|items| items.extend(from.into_iter().map(|v| v.as_ref().clone())));
        array
    }
}
impl IntoIterator for Array {
    type Item = JsValue;
    type IntoIter = std::vec::IntoIter<JsValue>;
    fn into_iter(self) -> Self::IntoIter {
        self.iter()
    }
}
impl<T: Into<JsValue>> Extend<T> for Array {
    fn extend<I: IntoIterator<Item = T>>(&mut self, from: I) {
        self.all(|items| items.extend(from.into_iter().map(Into::into)));
    }
}

impl Function {
    pub fn native(function: impl FnMut(&[JsValue]) -> JsValue + 'static) -> Self {
        let callback: Callback = RefCell::new(Box::new(function));
        Self::make(callback)
    }
    pub fn call(&self, given: &[JsValue]) -> Result<JsValue, JsValue> {
        let Some(callback) = self.native::<Callback>() else { return missing("not a function") };
        match callback.try_borrow_mut() {
            Ok(mut callback) => Ok(callback(given)),
            Err(_) => missing("the function is running already"),
        }
    }
    pub fn call0(&self, _: &JsValue) -> Result<JsValue, JsValue> {
        self.call(&[])
    }
    pub fn call1(&self, _: &JsValue, a: &JsValue) -> Result<JsValue, JsValue> {
        self.call(std::slice::from_ref(a))
    }
    pub fn call2(&self, _: &JsValue, a: &JsValue, b: &JsValue) -> Result<JsValue, JsValue> {
        self.call(&[a.clone(), b.clone()])
    }
    pub fn call3(&self, _: &JsValue, a: &JsValue, b: &JsValue, c: &JsValue) -> Result<JsValue, JsValue> {
        self.call(&[a.clone(), b.clone(), c.clone()])
    }
    pub fn apply(&self, _: &JsValue, given: &Array) -> Result<JsValue, JsValue> {
        self.call(&given.to_vec())
    }
}

#[allow(non_snake_case)]
pub mod Reflect {
    use super::*;

    pub fn get(object: &JsValue, name: &JsValue) -> Result<JsValue, JsValue> {
        if Array::is_array(object)
            && let Some(at) = name.as_f64()
        {
            return Ok(Array::from(object).get(at as u32));
        }
        Ok(object.property(&name.text()))
    }
    pub fn set(object: &JsValue, name: &JsValue, value: &JsValue) -> Result<bool, JsValue> {
        Ok(object.set_property(&name.text(), value.clone()))
    }
    pub fn has(object: &JsValue, name: &JsValue) -> Result<bool, JsValue> {
        Ok(!object.property(&name.text()).is_undefined())
    }
    pub fn apply(function: &Function, _: &JsValue, given: &Array) -> Result<JsValue, JsValue> {
        function.call(&given.to_vec())
    }
}

/// A page's own scripts are never run
pub fn eval(_: &str) -> Result<JsValue, JsValue> {
    missing("there are no scripts here")
}

// ---- promises

#[derive(Default)]
struct Later {
    result: Option<Result<JsValue, JsValue>>,
    waiting: Vec<Waker>,
}

impl Promise {
    /// One that is kept already
    pub fn kept(result: Result<JsValue, JsValue>) -> Self {
        Self::make(Rc::new(RefCell::new(Later { result: Some(result), waiting: vec![] })))
    }
    pub fn new(with: &mut dyn FnMut(Function, Function)) -> Self {
        let later = Rc::new(RefCell::new(Later::default()));
        let settles = |good: bool| {
            let later = later.clone();
            Function::native(move |given| {
                let value = given.first().cloned().unwrap_or_default();
                let mut later = later.borrow_mut();
                later.result.get_or_insert(if good { Ok(value) } else { Err(value) });
                later.waiting.drain(..).for_each(Waker::wake);
                JsValue::UNDEFINED
            })
        };
        with(settles(true), settles(false));
        Self::make(later)
    }
    pub fn resolve(value: &JsValue) -> Self {
        Self::kept(Ok(value.clone()))
    }
    pub fn settled(&self) -> Option<Result<JsValue, JsValue>> {
        match self.native::<Rc<RefCell<Later>>>() {
            Some(later) => later.borrow().result.clone(),
            None => Some(missing("not a promise")),
        }
    }
    pub fn wake(&self, waker: &Waker) {
        if let Some(later) = self.native::<Rc<RefCell<Later>>>() {
            later.borrow_mut().waiting.push(waker.clone());
        }
    }
}

// ---- numbers in memory

/// What is in an ArrayBuffer, and in the arrays that look at it
type Bytes = Rc<RefCell<Vec<u8>>>;

impl ArrayBuffer {
    pub fn byte_length(&self) -> u32 {
        self.native::<Bytes>().map_or(0, |b| b.borrow().len() as u32)
    }
}

macro_rules! typed {
    ($($name:ident $kind:ty;)*) => {$(
        class!($name: Object, "Object", "TypedArray");

        impl $name {
            const SIZE: usize = size_of::<$kind>();

            /// Of an ArrayBuffer, a list or another array
            pub fn new(from: &JsValue) -> Self {
                if let Some(bytes) = from.native::<Bytes>() {
                    return Self::make(bytes.clone());
                }
                let items: Vec<$kind> = Array::from(from).iter().map(|v| v.as_f64().unwrap_or(0.0) as $kind).collect();
                Self::of(&items)
            }
            pub fn new_with_length(length: u32) -> Self {
                Self::make(Rc::new(RefCell::new(vec![0u8; length as usize * Self::SIZE])) as Bytes)
            }
            fn of(from: &[$kind]) -> Self {
                Self::make(Rc::new(RefCell::new(Self::as_bytes(from).to_vec())) as Bytes)
            }
            fn as_bytes(from: &[$kind]) -> &[u8] {
                // Numbers have no gaps in them, and any byte is one
                unsafe { std::slice::from_raw_parts(from.as_ptr().cast(), size_of_val(from)) }
            }
            /// # Safety
            /// As safe as any: it is a copy here
            pub unsafe fn view(from: &[$kind]) -> Self {
                Self::of(from)
            }
            pub fn length(&self) -> u32 {
                self.byte_length() / Self::SIZE as u32
            }
            pub fn byte_length(&self) -> u32 {
                self.native::<Bytes>().map_or(0, |b| b.borrow().len() as u32)
            }
            pub fn buffer(&self) -> ArrayBuffer {
                ArrayBuffer::make(self.native::<Bytes>().cloned().unwrap_or_default())
            }
            pub fn to_vec(&self) -> Vec<$kind> {
                let bytes = self.native::<Bytes>().cloned().unwrap_or_default();
                let bytes = bytes.borrow();
                bytes.chunks_exact(Self::SIZE).map(|n| <$kind>::from_ne_bytes(n.try_into().unwrap())).collect()
            }
            /// Panics if the two aren't as long, as the real one does
            pub fn copy_to(&self, to: &mut [$kind]) {
                to.copy_from_slice(&self.to_vec());
            }
            pub fn copy_from(&self, from: &[$kind]) {
                if let Some(bytes) = self.native::<Bytes>() {
                    let mut bytes = bytes.borrow_mut();
                    let count = (bytes.len() / Self::SIZE).min(from.len());
                    bytes[..count * Self::SIZE].copy_from_slice(Self::as_bytes(&from[..count]));
                }
            }
            pub fn set_index(&self, at: u32, value: $kind) {
                if let Some(bytes) = self.native::<Bytes>()
                    && let Some(to) = bytes.borrow_mut().chunks_exact_mut(Self::SIZE).nth(at as usize)
                {
                    to.copy_from_slice(&value.to_ne_bytes());
                }
            }
            pub fn get_index(&self, at: u32) -> $kind {
                let bytes = self.native::<Bytes>().map(|bytes| bytes.borrow());
                let number = bytes.as_ref().and_then(|bytes| bytes.chunks_exact(Self::SIZE).nth(at as usize));
                number.map(|n| <$kind>::from_ne_bytes(n.try_into().unwrap())).unwrap_or_default()
            }
        }
        impl From<&[$kind]> for $name {
            fn from(from: &[$kind]) -> Self {
                Self::of(from)
            }
        }
    )*};
}
typed! {
    Int8Array i8;
    Uint8Array u8;
    Int16Array i16;
    Uint16Array u16;
    Int32Array i32;
    Uint32Array u32;
    Float32Array f32;
    Float64Array f64;
}

/// The bytes of an array or ArrayBuffer
pub fn bytes(of: &JsValue) -> Option<std::cell::Ref<'_, Vec<u8>>> {
    of.native::<Bytes>().map(|bytes| bytes.borrow())
}

// ---- the time

impl Date {
    fn at(&self) -> f64 {
        self.native::<RefCell<f64>>().map_or(f64::NAN, |at| *at.borrow())
    }
    pub fn now() -> f64 {
        chrono::Utc::now().timestamp_millis() as f64
    }
    pub fn new_0() -> Self {
        Self::make(RefCell::new(Self::now()))
    }
    pub fn new(at: &JsValue) -> Self {
        let read = |text: String| chrono::DateTime::parse_from_rfc3339(&text).or_else(|_| chrono::DateTime::parse_from_rfc2822(&text)).ok();
        let at = at.as_f64().or_else(|| at.as_string().and_then(read).map(|d| d.timestamp_millis() as f64));
        Self::make(RefCell::new(at.unwrap_or(f64::NAN)))
    }
    fn local(&self) -> chrono::DateTime<Local> {
        let at = self.at();
        let at = if at.is_finite() { at as i64 } else { 0 };
        Local.timestamp_millis_opt(at).earliest().unwrap_or_else(|| Local.timestamp_millis_opt(0).unwrap())
    }
    pub fn get_time(&self) -> f64 {
        self.at()
    }
    pub fn value_of(&self) -> f64 {
        self.at()
    }
    pub fn get_full_year(&self) -> u32 {
        self.local().year() as u32
    }
    pub fn get_month(&self) -> u32 {
        self.local().month0()
    }
    pub fn get_date(&self) -> u32 {
        self.local().day()
    }
    pub fn get_day(&self) -> u32 {
        self.local().weekday().num_days_from_sunday()
    }
    pub fn get_hours(&self) -> u32 {
        self.local().hour()
    }
    pub fn get_minutes(&self) -> u32 {
        self.local().minute()
    }
    pub fn get_seconds(&self) -> u32 {
        self.local().second()
    }
    pub fn get_milliseconds(&self) -> u32 {
        self.local().timestamp_subsec_millis()
    }
    /// JavaScript carries what is too much into the next larger part, and so does this
    fn put(&self, year: i64, month: i64, day: i64, seconds: i64, milliseconds: i64) -> f64 {
        let months = year.clamp(-200_000, 200_000) * 12 + month.clamp(-1 << 32, 1 << 32);
        let first = chrono::NaiveDate::from_ymd_opt(months.div_euclid(12).clamp(-200_000, 200_000) as i32, months.rem_euclid(12) as u32 + 1, 1);
        let at = first.and_then(|first| {
            let day = first.checked_add_signed(chrono::TimeDelta::try_days(day - 1)?)?;
            let time = day.and_hms_opt(0, 0, 0)?.checked_add_signed(chrono::TimeDelta::try_seconds(seconds)?)?;
            Some(Local.from_local_datetime(&time).earliest()?.timestamp_millis() + milliseconds)
        });
        let at = at.map_or(f64::NAN, |at| at as f64);
        if let Some(cell) = self.native::<RefCell<f64>>() {
            *cell.borrow_mut() = at;
        }
        at
    }
    fn parts(&self) -> [i64; 7] {
        let d = self.local();
        [d.year() as i64, d.month0() as i64, d.day() as i64, d.hour() as i64, d.minute() as i64, d.second() as i64, d.timestamp_subsec_millis() as i64]
    }
    fn set_part(&self, part: usize, value: u32) -> f64 {
        let mut p = self.parts();
        // (a number below nothing comes here as a very large one)
        p[part] = value as i32 as i64;
        self.put(p[0], p[1], p[2], p[3] * 3600 + p[4] * 60 + p[5], p[6])
    }
    pub fn set_full_year(&self, value: u32) -> f64 {
        self.set_part(0, value)
    }
    pub fn set_month(&self, value: u32) -> f64 {
        self.set_part(1, value)
    }
    pub fn set_date(&self, value: u32) -> f64 {
        self.set_part(2, value)
    }
    pub fn set_hours(&self, value: u32) -> f64 {
        self.set_part(3, value)
    }
    pub fn set_minutes(&self, value: u32) -> f64 {
        self.set_part(4, value)
    }
    pub fn set_seconds(&self, value: u32) -> f64 {
        self.set_part(5, value)
    }
    pub fn set_milliseconds(&self, value: u32) -> f64 {
        self.set_part(6, value)
    }
    /// As in the United States, which is what a Director movie of any language is most likely made for
    pub fn to_locale_date_string(&self, _: &str, _: &JsValue) -> JsString {
        JsValue::from(self.local().format("%m/%d/%Y").to_string()).unchecked_into()
    }
    pub fn to_locale_time_string_with_options(&self, _: &str, _: &JsValue) -> JsString {
        JsValue::from(self.local().format("%I:%M %p").to_string()).unchecked_into()
    }
}

impl From<JsString> for String {
    fn from(text: JsString) -> Self {
        text.as_string().unwrap_or_default()
    }
}
impl std::fmt::Display for JsString {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.text())
    }
}
impl PartialEq<str> for JsString {
    fn eq(&self, other: &str) -> bool {
        *self.as_ref() == *other
    }
}

#[allow(non_snake_case)]
pub mod JSON {
    use super::*;

    fn value(from: serde_json::Value) -> JsValue {
        match from {
            serde_json::Value::Null => JsValue::NULL,
            serde_json::Value::Bool(on) => on.into(),
            serde_json::Value::Number(number) => number.as_f64().unwrap_or(f64::NAN).into(),
            serde_json::Value::String(text) => text.into(),
            serde_json::Value::Array(items) => items.into_iter().map(value).collect::<Array>().into(),
            serde_json::Value::Object(all) => {
                let object = Object::new();
                for (name, item) in all {
                    object.set_property(&name, value(item));
                }
                object.into()
            }
        }
    }
    pub fn parse(text: &str) -> Result<JsValue, JsValue> {
        serde_json::from_str(text).map(value).map_err(|e| e.to_string().into())
    }
    fn json(from: &JsValue) -> serde_json::Value {
        match &from.0 {
            Value::Undefined | Value::Null => serde_json::Value::Null,
            Value::Bool(on) => (*on).into(),
            Value::Number(number) => (*number).into(),
            Value::String(text) => (**text).into(),
            Value::Object(_) if Array::is_array(from) => Array::from(from).iter().map(|v| json(&v)).collect::<Vec<_>>().into(),
            Value::Object(thing) => serde_json::Value::Object(thing.properties.borrow().iter().map(|(n, v)| (n.clone(), json(v))).collect()),
        }
    }
    pub fn stringify(from: &JsValue) -> Result<JsString, JsValue> {
        Ok(JsValue::from(json(from).to_string()).unchecked_into())
    }
}

/// Runs a function that was given as a listener
pub fn run(function: &JsValue, given: &[JsValue]) {
    let _ = Function::unchecked_from_js_ref(function).call(given);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_come_back_from_their_bytes() {
        let array = Float32Array::from(&[1.5f32, -2.0, 0.25][..]);
        assert_eq!((array.length(), array.byte_length()), (3, 12));
        assert_eq!(array.to_vec(), [1.5, -2.0, 0.25]);
        assert_eq!((array.get_index(1), array.get_index(3)), (-2.0, 0.0));
        array.set_index(1, 7.0);
        array.copy_from(&[3.0]);
        assert_eq!(array.to_vec(), [3.0, 7.0, 0.25]);
        array.copy_from(&[4.0; 9]);
        assert_eq!(array.to_vec(), [4.0; 3]);
        // another array on the same bytes, which don't come out even
        let odd = Uint8Array::from(&[1u8, 0, 2, 0, 9][..]);
        let words = Uint16Array::new(odd.buffer().as_ref());
        assert_eq!(words.to_vec(), [1, 2]);
        words.copy_from(&[5, 6, 7]);
        assert_eq!(odd.to_vec(), [5, 0, 6, 0, 9]);
        assert_eq!(words.get_index(2), 0);
        assert_eq!(*bytes(&odd).unwrap(), [5, 0, 6, 0, 9]);
    }
}
