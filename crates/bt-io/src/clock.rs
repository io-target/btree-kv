use std::rc::Rc;
use std::time::Duration;

/// The engine's only source of time. The caller supplies it, so the engine depends on no runtime and tests can run on
/// virtual time.
#[expect(
    async_fn_in_trait,
    reason = "one thread owns a clock handle: the futures need not be Send"
)]
pub trait Clock {
    /// Time since an origin that never changes. It never goes back.
    fn now(&self) -> Duration;

    /// Return once `d` has passed.
    async fn sleep(&self, d: Duration);
}

macro_rules! forward_clock {
    ($ty:ty) => {
        impl<C: Clock + ?Sized> Clock for $ty {
            fn now(&self) -> Duration {
                (**self).now()
            }
            async fn sleep(&self, d: Duration) {
                (**self).sleep(d).await
            }
        }
    };
}

forward_clock!(&C);
forward_clock!(Rc<C>);
