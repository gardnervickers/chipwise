//! The server's kind and parameter tables are read from the strategy specs.
//! These tests check the properties the lookups rely on, for every strategy
//! and setting, so a new one is covered without a golden to re-bless.

use std::collections::BTreeSet;

use chipwise_cam::spec::{self, DefaultValue};
use serde_json::{Value, json};

use crate::draft;

fn default_value(default: DefaultValue) -> Value {
    match default {
        DefaultValue::Number(value) => json!(value),
        DefaultValue::Text(value) => json!(value),
        DefaultValue::Bool(value) => json!(value),
    }
}

#[test]
fn every_strategy_setting_maps_to_its_native_key_and_accepts_its_default() {
    let machine = json!({"machine": {"maxFeed": 1000.0, "rpmMin": 100.0, "rpmMax": 20000.0}});
    for strategy in spec::specs().iter().filter(|strategy| strategy.listed) {
        let kind = strategy.native_kind.as_str();
        for setting in strategy.settings.iter().filter(|setting| setting.maps) {
            assert_eq!(
                draft::native_param(kind, setting.client),
                Some(setting.native),
                "{kind} {}",
                setting.client
            );
            let Some(default) = setting.default else {
                continue;
            };
            for settings in [json!({}), machine.clone()] {
                assert_eq!(
                    draft::param_error(setting.client, &default_value(default), &settings),
                    None,
                    "{kind} {} default",
                    setting.client
                );
            }
        }
    }
}

#[test]
fn every_client_kind_resolves_to_its_strategy_and_display_id() {
    for strategy in spec::specs().iter().filter(|strategy| strategy.listed) {
        let native = strategy.native_kind.as_str();
        assert!(draft::supports_kind(native), "{native}");
        let display = strategy
            .client_kinds
            .first()
            .map_or(native, |client| client.id);
        assert_eq!(chipwise::config::catalog::display_kind_id(native), display, "{native}");
        for client in strategy.client_kinds {
            assert_eq!(draft::native_kind(client.id), native, "{}", client.id);
        }
    }
    assert!(!draft::supports_kind("__unknown__"));
    assert_eq!(draft::native_kind("__unknown__"), "__unknown__");
}

#[test]
fn every_operation_kind_choice_is_a_strategy_client_kind() {
    let clients: BTreeSet<&str> = spec::specs()
        .iter()
        .flat_map(|strategy| strategy.client_kinds.iter().map(|client| client.id))
        .collect();
    for choice in chipwise::config::catalog::operation_kinds() {
        let id = choice["id"].as_str().unwrap();
        assert!(clients.contains(id), "{id}");
    }
}
