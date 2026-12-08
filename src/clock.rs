//! Wall clock that also works in WebAssembly, where `std::time::Instant`
//! is not available. In the browser the host page provides `now_ms`.

#[cfg(not(target_arch = "wasm32"))]
mod imp {
    use std::time::Instant;

    #[derive(Clone, Copy)]
    pub struct Clock(Instant);

    impl Clock {
        pub fn start() -> Clock {
            Clock(Instant::now())
        }
        pub fn elapsed_ms(&self) -> u64 {
            self.0.elapsed().as_millis() as u64
        }
    }
}

#[cfg(target_arch = "wasm32")]
mod imp {
    #[link(wasm_import_module = "env")]
    extern "C" {
        fn now_ms() -> f64;
    }

    #[derive(Clone, Copy)]
    pub struct Clock(f64);

    impl Clock {
        pub fn start() -> Clock {
            Clock(unsafe { now_ms() })
        }
        pub fn elapsed_ms(&self) -> u64 {
            (unsafe { now_ms() } - self.0).max(0.0) as u64
        }
    }
}

pub use imp::Clock;
