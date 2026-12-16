//! Асинхронный запуск и время: на компьютере и телефоне это tokio, в браузере — цикл событий страницы.
#[cfg(not(target_arch = "wasm32"))]
mod imp {
    use std::{future::Future, time::Duration};
    pub use std::time::Instant;

    pub struct Rt(tokio::runtime::Runtime);

    impl Rt {
        pub fn new() -> Self {
            Self(tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build().expect("runtime"))
        }
        pub fn spawn(&self, future: impl Future<Output = ()> + Send + 'static) {
            self.0.spawn(future);
        }
    }

    pub fn detach(future: impl Future<Output = ()> + Send + 'static) {
        tokio::spawn(future);
    }

    pub async fn sleep(time: Duration) {
        tokio::time::sleep(time).await;
    }
}

#[cfg(target_arch = "wasm32")]
mod imp {
    use std::{future::Future, time::Duration};
    pub use web_time::Instant;

    pub struct Rt;

    impl Rt {
        pub fn new() -> Self {
            Rt
        }
        pub fn spawn(&self, future: impl Future<Output = ()> + 'static) {
            detach(future);
        }
    }

    pub fn detach(future: impl Future<Output = ()> + 'static) {
        wasm_bindgen_futures::spawn_local(future);
    }

    pub async fn sleep(time: Duration) {
        gloo_timers::future::TimeoutFuture::new(time.as_millis() as u32).await;
    }
}

pub use imp::*;
