//! What would reach outside: all of it is here to say that it can't

use crate::canvas::ImageBitmap;
use crate::page::{Event, EventTarget, Window};
use js_sys::Promise;
use wasm_bindgen::{JsValue, class};

class!(Request: js_sys::Object, "Object");
class!(RequestInit: js_sys::Object, "Object");
class!(Response: js_sys::Object, "Object");
class!(Headers: js_sys::Object, "Object");
class!(FormData: js_sys::Object, "Object");
class!(Blob: js_sys::Object, "Object");
class!(BlobPropertyBag: js_sys::Object, "Object");
class!(Url: js_sys::Object, "Object");
class!(ReadableStream: js_sys::Object, "Object");
class!(ReadableStreamDefaultReader: js_sys::Object, "Object");
class!(WebSocket: EventTarget, "EventTarget", "Object");
class!(MessageEvent: Event, "Event", "Object");
class!(CloseEvent: Event, "Event", "Object");
class!(ErrorEvent: Event, "Event", "Object");

fn no<T>() -> Result<T, JsValue> {
    Err("there is no network".into())
}
fn never() -> Promise {
    Promise::kept(no())
}

#[derive(Clone, Copy)]
pub enum RequestMode {
    Cors,
    NoCors,
    SameOrigin,
}
#[derive(Clone, Copy, PartialEq)]
pub enum BinaryType {
    Blob,
    Arraybuffer,
}

impl Window {
    pub fn fetch_with_request(&self, _: &Request) -> Promise {
        never()
    }
    pub fn fetch_with_str(&self, _: &str) -> Promise {
        never()
    }
    pub fn create_image_bitmap_with_blob(&self, _: &Blob) -> Result<Promise, JsValue> {
        no()
    }
}
impl Request {
    pub fn new_with_str(_: &str) -> Result<Request, JsValue> {
        Ok(Self::make(()))
    }
    pub fn new_with_str_and_init(_: &str, _: &RequestInit) -> Result<Request, JsValue> {
        Ok(Self::make(()))
    }
}
impl RequestInit {
    #[allow(clippy::new_without_default)]
    pub fn new() -> Self {
        Self::make(())
    }
    pub fn method(&mut self, _: &str) -> &mut Self {
        self
    }
    pub fn body(&mut self, _: Option<&JsValue>) -> &mut Self {
        self
    }
    pub fn headers(&mut self, _: &JsValue) -> &mut Self {
        self
    }
    pub fn set_method(&self, _: &str) {}
    pub fn set_mode(&self, _: RequestMode) {}
    pub fn set_body(&self, _: &JsValue) {}
    pub fn set_headers(&self, _: &JsValue) {}
}
impl Headers {
    pub fn new() -> Result<Headers, JsValue> {
        Ok(Self::make(()))
    }
    pub fn set(&self, _: &str, _: &str) -> Result<(), JsValue> {
        Ok(())
    }
    pub fn append(&self, _: &str, _: &str) -> Result<(), JsValue> {
        Ok(())
    }
    pub fn get(&self, _: &str) -> Result<Option<String>, JsValue> {
        Ok(None)
    }
}
impl FormData {
    pub fn new() -> Result<FormData, JsValue> {
        Ok(Self::make(()))
    }
    pub fn append_with_str(&self, _: &str, _: &str) -> Result<(), JsValue> {
        Ok(())
    }
}
impl Response {
    pub fn new_with_opt_blob(_: Option<&Blob>) -> Result<Response, JsValue> {
        no()
    }
    pub fn ok(&self) -> bool {
        false
    }
    pub fn status(&self) -> u16 {
        0
    }
    pub fn headers(&self) -> Headers {
        Headers::make(())
    }
    pub fn body(&self) -> Option<ReadableStream> {
        None
    }
    pub fn blob(&self) -> Result<Promise, JsValue> {
        no()
    }
    pub fn array_buffer(&self) -> Result<Promise, JsValue> {
        no()
    }
}
impl ReadableStream {
    pub fn get_reader(&self) -> js_sys::Object {
        js_sys::Object::new()
    }
}
impl ReadableStreamDefaultReader {
    pub fn read(&self) -> Promise {
        never()
    }
}
impl Blob {
    pub fn new_with_buffer_source_sequence_and_options(_: &JsValue, _: &BlobPropertyBag) -> Result<Blob, JsValue> {
        no()
    }
    pub fn new_with_u8_array_sequence_and_options(_: &JsValue, _: &BlobPropertyBag) -> Result<Blob, JsValue> {
        no()
    }
    pub fn size(&self) -> f64 {
        0.0
    }
    pub fn new_with_u8_array_sequence(_: &JsValue) -> Result<Blob, JsValue> {
        no()
    }
}
impl BlobPropertyBag {
    #[allow(clippy::new_without_default)]
    pub fn new() -> Self {
        Self::make(())
    }
    pub fn type_(&mut self, _: &str) -> &mut Self {
        self
    }
}
impl Url {
    pub fn create_object_url_with_blob(_: &Blob) -> Result<String, JsValue> {
        no()
    }
    pub fn revoke_object_url(_: &str) -> Result<(), JsValue> {
        Ok(())
    }
}
impl WebSocket {
    pub fn new(_: &str) -> Result<WebSocket, JsValue> {
        no()
    }
    pub fn ready_state(&self) -> u16 {
        3
    }
    pub fn set_binary_type(&self, _: BinaryType) {}
    pub fn set_onmessage(&self, _: Option<&js_sys::Function>) {}
    pub fn set_onerror(&self, _: Option<&js_sys::Function>) {}
    pub fn set_onclose(&self, _: Option<&js_sys::Function>) {}
    pub fn set_onopen(&self, _: Option<&js_sys::Function>) {}
    pub fn send_with_u8_array(&self, _: &[u8]) -> Result<(), JsValue> {
        no()
    }
    pub fn send_with_str(&self, _: &str) -> Result<(), JsValue> {
        no()
    }
    pub fn close(&self) -> Result<(), JsValue> {
        Ok(())
    }
}
impl MessageEvent {
    pub fn data(&self) -> JsValue {
        JsValue::UNDEFINED
    }
}
impl CloseEvent {
    pub fn code(&self) -> u16 {
        0
    }
    pub fn reason(&self) -> String {
        String::new()
    }
    pub fn was_clean(&self) -> bool {
        true
    }
}
impl ImageBitmap {
    pub fn width(&self) -> u32 {
        0
    }
    pub fn height(&self) -> u32 {
        0
    }
}
