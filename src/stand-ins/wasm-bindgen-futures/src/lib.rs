//! Waits for promises where there is no browser (see wasm-bindgen beside this).

use js_sys::Promise;
use std::future::Future;
use std::pin::Pin;
use std::task::{Context, Poll};
use wasm_bindgen::JsValue;

pub struct JsFuture(Promise);

impl From<Promise> for JsFuture {
    fn from(promise: Promise) -> Self {
        Self(promise)
    }
}

impl Future for JsFuture {
    type Output = Result<JsValue, JsValue>;
    fn poll(self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<Self::Output> {
        match self.0.settled() {
            Some(result) => Poll::Ready(result),
            None => {
                self.0.wake(context.waker());
                Poll::Pending
            }
        }
    }
}

pub fn spawn_local(future: impl Future<Output = ()> + 'static) {
    async_std::task::spawn_local(future);
}
