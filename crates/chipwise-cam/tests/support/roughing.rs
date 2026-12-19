//! Plan as the application does, with native adaptive roughing.
//! The crate's own production registry leaves roughing unavailable.

use chipwise_cam::{
    engine::NextRegistry,
    spec::{adaptive, targets::ROUGHING},
};
use chipwise_roughing_adapter::NativeAdapter;

pub fn registry() -> &'static NextRegistry {
    static REGISTRY: std::sync::OnceLock<NextRegistry> = std::sync::OnceLock::new();
    REGISTRY.get_or_init(|| {
        let mut registry = NextRegistry::with_builtin_strategies();
        registry.register_recorded_strategy(ROUGHING, NativeAdapter, adaptive::LABEL);
        registry
    })
}
