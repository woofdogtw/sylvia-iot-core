//! Memory model implementation.

use std::num::NonZeroUsize;

pub mod device;
pub mod device_route;
pub mod network_route;

/// Default cache size for invalid (zero) sizes.
const DEF_CACHE_SIZE: NonZeroUsize = NonZeroUsize::new(10_000).unwrap();

/// To get the cache size. Zero means the default size.
fn cache_size(size: usize) -> NonZeroUsize {
    NonZeroUsize::new(size).unwrap_or(DEF_CACHE_SIZE)
}
