//! The page: its window, its elements and what it keeps

use crate::canvas::HtmlCanvasElement;
use js_sys::Function;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Instant;
use wasm_bindgen::{JsCast, JsValue, class};

class!(EventTarget: js_sys::Object, "Object");
class!(Window: EventTarget, "EventTarget", "Object");
class!(Document: EventTarget, "EventTarget", "Object");
class!(Element: EventTarget, "Object");
class!(HtmlElement: Element, "Element", "EventTarget", "Object");
class!(CssStyleDeclaration: js_sys::Object, "Object");
class!(Storage: js_sys::Object, "Object");
class!(Location: js_sys::Object, "Object");
class!(Navigator: js_sys::Object, "Object");
class!(Screen: js_sys::Object, "Object");
class!(Performance: js_sys::Object, "Object");
class!(Crypto: js_sys::Object, "Object");
class!(Clipboard: js_sys::Object, "Object");
class!(Event: js_sys::Object, "Object");
class!(CustomEvent: Event, "Event", "Object");
class!(CustomEventInit: js_sys::Object, "Object");

impl EventTarget {
    pub fn add_event_listener_with_callback(&self, event: &str, function: &Function) -> Result<(), JsValue> {
        self.set_property(&format!("on {event}"), function.into());
        Ok(())
    }
    pub fn dispatch_event(&self, _: &Event) -> Result<bool, JsValue> {
        Ok(true)
    }
}

impl Event {
    pub fn prevent_default(&self) {}
}
impl CustomEventInit {
    #[allow(clippy::new_without_default)]
    pub fn new() -> Self {
        Self::make(())
    }
    pub fn set_detail(&self, _: &JsValue) {}
}
impl CustomEvent {
    pub fn new_with_event_init_dict(_: &str, _: &CustomEventInit) -> Result<CustomEvent, JsValue> {
        Ok(Self::make(()))
    }
}

/// What a game has kept, by name, and whether it changed since the last look
#[derive(Default)]
pub struct Kept {
    pub items: RefCell<Vec<(String, String)>>,
    pub changed: Cell<bool>,
}

struct Page {
    window: Window,
    document: Document,
    storage: Storage,
    kept: Rc<Kept>,
    start: Instant,
}

thread_local! {
    static PAGE: Page = {
        let kept = Rc::new(Kept::default());
        Page { window: Window::make(()), document: Document::make(()), storage: Storage::make(kept.clone()), kept, start: Instant::now() }
    };
}

/// For the program: what the game has kept
pub fn kept() -> Rc<Kept> {
    PAGE.with(|page| page.kept.clone())
}

pub fn window() -> Option<Window> {
    Some(PAGE.with(|page| page.window.clone()))
}

impl Window {
    pub fn document(&self) -> Option<Document> {
        Some(PAGE.with(|page| page.document.clone()))
    }
    pub fn local_storage(&self) -> Result<Option<Storage>, JsValue> {
        Ok(Some(PAGE.with(|page| page.storage.clone())))
    }
    pub fn performance(&self) -> Option<Performance> {
        Some(Performance::make(()))
    }
    pub fn location(&self) -> Location {
        Location::make(())
    }
    pub fn navigator(&self) -> Navigator {
        Navigator::make(())
    }
    pub fn screen(&self) -> Result<Screen, JsValue> {
        Err("there is no screen".into())
    }
    pub fn crypto(&self) -> Result<Crypto, JsValue> {
        Err("not here".into())
    }
    pub fn device_pixel_ratio(&self) -> f64 {
        1.0
    }
    pub fn open_with_url_and_target(&self, _: &str, _: &str) -> Result<Option<Window>, JsValue> {
        Err("links aren't opened".into())
    }
    pub fn alert_with_message(&self, text: &str) -> Result<(), JsValue> {
        log::info!("the game says: {text}");
        Ok(())
    }
    pub fn confirm_with_message(&self, text: &str) -> Result<bool, JsValue> {
        log::info!("the game asks: {text}");
        Ok(false)
    }
    pub fn request_animation_frame(&self, _: &Function) -> Result<i32, JsValue> {
        Err("the program draws when it is time".into())
    }
}
impl Performance {
    pub fn now(&self) -> f64 {
        PAGE.with(|page| page.start.elapsed().as_secs_f64() * 1000.0)
    }
}
impl Location {
    pub fn href(&self) -> Result<String, JsValue> {
        Ok("http://localhost/".into())
    }
    pub fn protocol(&self) -> Result<String, JsValue> {
        Ok("http:".into())
    }
    pub fn origin(&self) -> Result<String, JsValue> {
        Ok("http://localhost".into())
    }
}
impl Navigator {
    pub fn hardware_concurrency(&self) -> f64 {
        4.0
    }
    pub fn user_agent(&self) -> Result<String, JsValue> {
        Ok(String::new())
    }
    pub fn language(&self) -> Option<String> {
        None
    }
    pub fn clipboard(&self) -> Clipboard {
        Clipboard::make(())
    }
}
impl Clipboard {
    pub fn write_text(&self, _: &str) -> js_sys::Promise {
        js_sys::Promise::kept(Err("there is no clipboard".into()))
    }
}
impl Crypto {
    pub fn get_random_values_with_u8_array(&self, _: &mut [u8]) -> Result<js_sys::Object, JsValue> {
        Err("not here".into())
    }
}
impl Screen {
    pub fn width(&self) -> Result<i32, JsValue> {
        Err("there is no screen".into())
    }
    pub fn height(&self) -> Result<i32, JsValue> {
        Err("there is no screen".into())
    }
    pub fn color_depth(&self) -> Result<i32, JsValue> {
        Ok(24)
    }
    pub fn pixel_depth(&self) -> Result<i32, JsValue> {
        Ok(24)
    }
}

impl Storage {
    /// As browsers allow
    const MOST: usize = 5 << 20;

    pub fn get_item(&self, name: &str) -> Result<Option<String>, JsValue> {
        let Some(kept) = self.native::<Rc<Kept>>() else { return Ok(None) };
        Ok(kept.items.borrow().iter().find(|(n, _)| n == name).map(|(_, v)| v.clone()))
    }
    pub fn set_item(&self, name: &str, value: &str) -> Result<(), JsValue> {
        let Some(kept) = self.native::<Rc<Kept>>() else { return Ok(()) };
        let mut items = kept.items.borrow_mut();
        let others: usize = items.iter().filter(|(n, _)| n != name).map(|(n, v)| n.len() + v.len()).sum();
        if others + name.len() + value.len() > Self::MOST {
            return Err("there is no more room".into());
        }
        match items.iter_mut().find(|(n, _)| n == name) {
            Some((_, old)) if old == value => return Ok(()),
            Some((_, old)) => *old = value.into(),
            None => items.push((name.into(), value.into())),
        }
        kept.changed.set(true);
        Ok(())
    }
    pub fn remove_item(&self, name: &str) -> Result<(), JsValue> {
        if let Some(kept) = self.native::<Rc<Kept>>() {
            kept.items.borrow_mut().retain(|(n, _)| n != name);
            kept.changed.set(true);
        }
        Ok(())
    }
}

impl Document {
    pub fn create_element(&self, name: &str) -> Result<Element, JsValue> {
        Ok(if name == "canvas" { HtmlCanvasElement::blank().unchecked_into() } else { HtmlElement::make(()).unchecked_into() })
    }
    pub fn get_element_by_id(&self, _: &str) -> Option<Element> {
        None
    }
    pub fn query_selector(&self, _: &str) -> Result<Option<Element>, JsValue> {
        Ok(None)
    }
    pub fn body(&self) -> Option<HtmlElement> {
        None
    }
    pub fn hidden(&self) -> bool {
        false
    }
}

impl Element {
    pub fn set_attribute(&self, name: &str, value: &str) -> Result<(), JsValue> {
        self.set_property(name, value.into());
        Ok(())
    }
    pub fn append_child(&self, child: &JsValue) -> Result<Element, JsValue> {
        Ok(child.clone().unchecked_into())
    }
    pub fn remove(&self) {}
    pub fn set_id(&self, _: &str) {}
    pub fn set_inner_html(&self, _: &str) {}
    pub fn parent_element(&self) -> Option<Element> {
        None
    }
    pub fn parent_node(&self) -> Option<Element> {
        None
    }
    pub fn first_child(&self) -> Option<Element> {
        None
    }
    pub fn remove_child(&self, child: &JsValue) -> Result<Element, JsValue> {
        Ok(child.clone().unchecked_into())
    }
}
impl HtmlElement {
    pub fn click(&self) {}
    pub fn style(&self) -> CssStyleDeclaration {
        if self.property("style").is_undefined() {
            self.set_property("style", CssStyleDeclaration::make(()).into());
        }
        self.property("style").unchecked_into()
    }
}
impl CssStyleDeclaration {
    pub fn set_property(&self, name: &str, value: &str) -> Result<(), JsValue> {
        JsValue::set_property(self, name, value.into());
        Ok(())
    }
    pub fn remove_property(&self, name: &str) -> Result<String, JsValue> {
        JsValue::set_property(self, name, JsValue::UNDEFINED);
        Ok(String::new())
    }
    pub fn get_property_value(&self, name: &str) -> Result<String, JsValue> {
        Ok(self.property(name).as_string().unwrap_or_default())
    }
}

/// A page's log, which is this program's
pub mod console {
    use wasm_bindgen::JsValue;

    pub fn log_1(text: &JsValue) {
        log::debug!("{}", text.text());
    }
    pub fn log_2(text: &JsValue, more: &JsValue) {
        log::debug!("{} {}", text.text(), more.text());
    }
    pub fn warn_1(text: &JsValue) {
        log::warn!("{}", text.text());
    }
    pub fn error_1(text: &JsValue) {
        log::error!("{}", text.text());
    }
}
