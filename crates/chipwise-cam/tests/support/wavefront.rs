//! Plan as the application does, with both native roughing methods.
//! The crate's own production registry leaves roughing unavailable.

use chipwise_cam::{engine::NextRegistry, spec::targets::ROUGHING};
use chipwise_s5_adapter::{NativeAdapter, Settings};

pub fn registry() -> &'static NextRegistry {
    static REGISTRY: std::sync::OnceLock<NextRegistry> = std::sync::OnceLock::new();
    REGISTRY.get_or_init(|| {
        let mut registry = NextRegistry::with_builtin_strategies();
        registry.register_recorded_strategy(
            ROUGHING,
            NativeAdapter::built_in(Settings::default()),
            "Wavefront PolygonFlow default settings",
        );
        registry
    })
}
