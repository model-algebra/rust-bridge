//! The generated code compiles, without warnings, and works: a crate is written with the code of several models and
//! tests of it, and `cargo test` runs there (offline: its dependencies must be in the local registry).
use std::path::PathBuf;
use std::process::Command;

use model_algebra_common::{Model, ModelBridge, ModelSet, ModelSetBridge};
use rust_bridge::*;
use serde_json::{Value, json};

fn read(name: &str) -> Value {
    let path = format!("{}/tests/fixtures/{name}", env!("CARGO_MANIFEST_DIR"));
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

pub fn item() -> Value {
    json!({
        "metadata": { "name": "Item", "version": "1.0.0", "description": "A thing\nwith two lines" },
        "fields": [
            { "name": "id", "type": "INT32", "constraints": { "primaryKey": true, "nullable": false } },
            { "name": "small", "type": "INT16", "constraints": { "nullable": true } },
            { "name": "code", "type": "STRING", "parameters": { "length": 5 }, "constraints": { "regex": "^[A-Z]+$", "unique": true } },
            { "name": "qty", "type": "INT32", "constraints": { "min": 1, "max": 10 } },
            { "name": "status", "type": "ENUM", "parameters": { "values": ["NEW", "DONE"] } },
            { "name": "color", "type": "TEXT", "constraints": { "enum": ["red", "green"], "nullable": true } },
            { "name": "days", "type": "ARRAY", "parameters": { "items": { "type": "ENUM", "parameters": { "values": ["MON", "TUE"] } } } },
            { "name": "startDate", "type": "DATE" },
            { "name": "endDate", "type": "DATE", "constraints": { "nullable": true } },
            { "name": "ownerId", "type": "INT64", "constraints": { "foreignKey": { "ref": "User", "field": "id" } } },
            { "name": "price", "type": "DECIMAL", "constraints": { "min": 0.5, "nullable": true } },
            { "name": "tags", "type": "ARRAY", "parameters": { "items": { "type": "STRING" } }, "constraints": { "enum": ["a", "b"], "nullable": true } },
            { "name": "type", "type": "UNION", "parameters": { "oneOf": [{ "type": "TEXT" }, { "type": "INT32" }] }, "constraints": { "nullable": true } },
            { "name": "parent", "type": "OBJECT", "parameters": { "ref": "Item" }, "constraints": { "nullable": true } }
        ],
        "constraints": [
            { "name": "ck_dates", "type": "check", "rule": { "field": "endDate", "op": ">=", "otherField": "startDate" } },
            { "name": "ck_start", "type": "check", "rule": { "field": "startDate", "op": ">=", "value": "2020-01-01" } },
            { "name": "ck_qty", "type": "check", "rule": { "field": "qty", "op": "!=", "value": 7 } },
            { "name": "uq_code", "type": "unique", "fields": ["code"] }
        ]
    })
}

pub fn offer() -> Value {
    json!({
        "metadata": { "name": "Offer", "version": "1.0.0" },
        "fields": [
            { "name": "age", "type": "RANGE", "parameters": { "items": { "type": "INT16" } } },
            { "name": "price", "type": "RANGE", "parameters": { "items": { "type": "DECIMAL" } }, "constraints": { "nullable": true } },
            { "name": "period", "type": "RANGE", "parameters": { "items": { "type": "DATE" } }, "constraints": { "nullable": true } },
            { "name": "hours", "type": "ARRAY", "parameters": { "items": { "type": "RANGE", "parameters": { "items": { "type": "TIME" } } } } }
        ]
    })
}

const TESTS: &str = r#"
#[cfg(test)]
mod tests {
    #[test]
    fn ranges() {
        use super::offer::Offer;
        let json = json!({
            "age": { "min": 6, "max": 12 }, "price": null, "period": { "min": "2026-05-01", "max": "2026-05-31" },
            "hours": [{ "min": "09:00:00", "max": "18:00:00" }]
        });
        let offer: Offer = serde_json::from_value(json.clone()).unwrap();
        assert!(offer.age.contains(&12) && !offer.age.contains(&13));
        assert!(offer.period.as_ref().unwrap().contains(&"2026-05-31".parse().unwrap()));
        assert_eq!(serde_json::to_value(&offer).unwrap(), json);
        let mut invalid = json;
        invalid["age"]["min"] = json!(13);
        assert!(serde_json::from_value::<Offer>(invalid).is_err());
    }

    use super::item::*;
    use serde_json::json;

    fn valid() -> Item {
        Item {
            id: 1, small: None, code: "ABC".into(), qty: 5, status: ItemStatus::New, color: None, days: vec![ItemDaysItem::Mon],
            start_date: "2024-01-01".parse().unwrap(), end_date: Some("2024-02-01".parse().unwrap()), owner_id: 7,
            price: None, tags: None, r#type: None, parent: None,
        }
    }

    fn errors(change: impl Fn(&mut Item)) -> Vec<String> {
        let mut item = valid();
        change(&mut item);
        item.validate()
    }

    #[test]
    fn checks_constraints() {
        assert!(valid().validate().is_empty());
        assert_eq!(errors(|i| i.code = "ABCDEF".into()), ["code must be at most 5 characters"]);
        assert_eq!(errors(|i| i.code = "abc".into()), ["code must match ^[A-Z]+$"]);
        assert_eq!(errors(|i| i.qty = 0), ["qty must be at least 1"]);
        assert_eq!(errors(|i| i.qty = 11), ["qty must be at most 10"]);
        assert_eq!(errors(|i| i.qty = 7), ["ck_qty failed: qty != 7"]);
        assert_eq!(errors(|i| i.color = Some("blue".into())), ["color must be one of \"red\", \"green\""]);
        assert_eq!(errors(|i| i.tags = Some(vec!["a".into(), "c".into()])), ["tags may only contain \"a\", \"b\""]);
        assert_eq!(errors(|i| i.price = Some(0.1)), ["price must be at least 0.5"]);
        assert_eq!(errors(|i| i.end_date = Some("2023-12-01".parse().unwrap())), ["ck_dates failed: endDate >= startDate"]);
        assert_eq!(errors(|i| { i.start_date = "2019-01-01".parse().unwrap(); i.end_date = None; }), ["ck_start failed: startDate >= \"2020-01-01\""]);
        assert!(errors(|i| { i.small = None; i.color = None; i.end_date = None; }).is_empty());
    }

    #[test]
    fn reads_and_writes_json() {
        let text = json!({
            "id": 1, "code": "ABC", "qty": 5, "status": "NEW", "days": ["MON", "TUE"], "startDate": "2024-01-01",
            "ownerId": 7, "type": 3, "parent": { "id": 2, "code": "X", "qty": 1, "status": "DONE", "days": [], "startDate": "2024-01-01", "ownerId": 7 }
        });
        let item: Item = serde_json::from_value(text).unwrap();
        assert_eq!(item.status, ItemStatus::New);
        assert_eq!(item.r#type, Some(ItemType::Int32(3)));
        assert_eq!(item.parent.as_ref().unwrap().status, ItemStatus::Done);
        let written = serde_json::to_value(&item).unwrap();
        assert_eq!(written["startDate"], "2024-01-01");
        assert_eq!(written["days"], json!(["MON", "TUE"]));
        assert_eq!(written["endDate"], serde_json::Value::Null);
        assert!(serde_json::from_value::<Item>(json!({ "id": 1 })).is_err());
        assert_eq!(ItemStatus::ALL.map(ItemStatus::as_str), ["NEW", "DONE"]);
    }

    #[test]
    fn builds_field_by_field() {
        let builder = Item::builder().id(1);
        assert_eq!(builder.missing(), ["code", "qty", "status", "days", "startDate", "ownerId"]);
        assert_eq!(builder.clone().build().unwrap_err(), "Cannot build Item, missing: code, qty, status, days, startDate, ownerId");
        let item = builder.code("ABC").qty(5).status(ItemStatus::New).days(vec![]).start_date("2024-01-01".parse().unwrap()).owner_id(7).build().unwrap();
        assert_eq!(item.small, None);
        assert!(item.validate().is_empty());
    }

    #[test]
    fn string_dates() {
        use super::string_dates::*;
        let item = Item::builder().id(1).code("ABC").qty(5).status(ItemStatus::New).days(vec![]).start_date("2019-05-01").owner_id(7).build().unwrap();
        assert_eq!(item.validate(), ["ck_start failed: startDate >= \"2020-01-01\""]);
    }
}
"#;

#[test]
fn generated_code_compiles_and_works() {
    let item = Model::from_json(&item()).unwrap();
    let examples = ModelSet::from_json(&[
        read("user_core_add_extended.json"),
        read("all_types_model.json"),
        read("person_search_model.json"),
    ])
    .unwrap();
    let shop: Vec<Value> = ["user", "delivery_type", "discount", "product", "order"]
        .iter()
        .map(|n| read(&format!("shop_database/{n}.json")))
        .collect();
    let exact = RustBridgeOptions {
        decimal: DecimalType::String,
        uuid: UuidType::Uuid,
        derives: vec!["Default".into()],
        validate: true,
        builder: true,
        ..Default::default()
    };
    let modules = [
        ("item", RustBridge::default().to_target(&item).unwrap()),
        (
            "offer",
            RustBridge::default()
                .to_target(&Model::from_json(&offer()).unwrap())
                .unwrap(),
        ),
        (
            "string_dates",
            RustBridge::new(RustBridgeOptions {
                dates: DateTypes::String,
                ..Default::default()
            })
            .to_target(&item)
            .unwrap(),
        ),
        (
            "examples",
            RustSetBridge::default().to_target(&examples).unwrap(),
        ),
        (
            "exact",
            RustSetBridge::new(RustBridgeOptions {
                derives: vec![],
                ..exact
            })
            .to_target(&examples)
            .unwrap(),
        ),
        (
            "shop",
            RustSetBridge::default()
                .to_target(&ModelSet::from_json(&shop).unwrap())
                .unwrap(),
        ),
        (
            "user_extended",
            RustBridge::default()
                .to_target(&Model::from_json(&read("user_extended_model.json")).unwrap())
                .unwrap(),
        ),
        (
            "user_core",
            RustBridge::new(RustBridgeOptions {
                builder: false,
                validate: false,
                ..Default::default()
            })
            .to_target(&Model::from_json(&read("user_core_model.json")).unwrap())
            .unwrap(),
        ),
    ];
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("generated-check");
    std::fs::create_dir_all(dir.join("src")).unwrap();
    std::fs::write(
        dir.join("Cargo.toml"),
        format!(
            r#"[package]
name = "generated-check"
version = "0.1.0"
edition = "2024"

[dependencies]
chrono = {{ version = "0.4", features = ["serde"] }}
model-algebra-common = {{ path = "{}/../common-rust" }}
regex = "1"
serde = {{ version = "1", features = ["derive"] }}
serde_json = "1"
uuid = {{ version = "1", features = ["serde"] }}
"#,
            env!("CARGO_MANIFEST_DIR")
        ),
    )
    .unwrap();
    let mut lib = String::from("#![deny(warnings)]\n#![allow(dead_code)]\n");
    for (name, code) in &modules {
        lib.push_str(&format!("\npub mod {name} {{\n{code}}}\n"));
    }
    lib.push_str(TESTS);
    std::fs::write(dir.join("src/lib.rs"), &lib).unwrap();
    let output = Command::new(env!("CARGO"))
        .args(["test", "--offline", "--quiet"])
        .current_dir(&dir)
        .env("CARGO_TARGET_DIR", dir.join("target"))
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}\n{}\n{lib}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    // Clippy finds nothing either, when it is installed
    let clippy = Command::new(env!("CARGO"))
        .args([
            "clippy",
            "--offline",
            "--quiet",
            "--all-targets",
            "--",
            "-D",
            "warnings",
        ])
        .current_dir(&dir)
        .env("CARGO_TARGET_DIR", dir.join("target"))
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&clippy.stderr);
    assert!(
        clippy.status.success() || stderr.contains("no such command"),
        "{stderr}"
    );
}

#[test]
fn output_of_a_small_model() {
    let model = Model::from_json(&json!({
        "metadata": { "name": "User", "version": "1.0.0" },
        "fields": [
            { "name": "id", "type": "INT64", "constraints": { "primaryKey": true } },
            { "name": "email", "type": "STRING", "description": "Login", "parameters": { "length": 100 } },
            { "name": "age", "type": "INT16", "constraints": { "min": 0, "nullable": true } }
        ]
    })).unwrap();
    let code = RustBridge::new(RustBridgeOptions {
        builder: false,
        ..Default::default()
    })
    .to_target(&model)
    .unwrap();
    assert_eq!(
        code,
        r#"#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct User {
    pub id: i64,
    /// Login
    pub email: String,
    #[serde(default)]
    pub age: Option<i16>,
}

impl User {
    /// Returns constraint violations; an empty list means the value is valid.
    pub fn validate(&self) -> Vec<String> {
        let mut errors = Vec::new();
        {
            let value = &self.email;
            if value.chars().count() > 100 {
                errors.push("email must be at most 100 characters".to_string());
            }
        }
        if self.age.as_ref().is_some_and(|value| *value < 0) {
            errors.push("age must be at least 0".to_string());
        }
        errors
    }
}
"#
    );
}

#[test]
fn errors() {
    let t = |fields: Value| {
        RustBridge::default()
            .to_target(
                &Model::from_json(&json!({ "metadata": { "name": "T" }, "fields": fields }))
                    .unwrap(),
            )
            .unwrap_err()
            .to_string()
    };
    assert_eq!(
        t(json!([{ "name": "a", "type": "MONEY" }])),
        "Unsupported field type: MONEY for field a"
    );
    assert!(
        t(json!([{ "name": "a", "type": "ENUM" }]))
            .contains("ENUM field a requires parameters.values")
    );
    assert!(
        t(json!([{ "name": "a", "type": "UNION", "parameters": { "oneOf": [] } }]))
            .contains("UNION field a requires non-empty parameters.oneOf")
    );
    assert!(
        t(json!([{ "name": "a", "type": "ARRAY" }]))
            .contains("ARRAY field a requires parameters.items with a type")
    );
    assert!(
        t(json!([{ "name": "a", "type": "RANGE", "parameters": { "items": { "type": "TEXT" } } }]))
            .contains("RANGE field a requires parameters.items with a numeric or date type")
    );
    assert!(
        t(json!([{ "name": "a", "type": "RANGE", "parameters": { "items": { "type": "INT32" } }, "constraints": { "min": 1 } }]))
            .contains("min and max constraints require a numeric type")
    );
    assert!(
        t(json!([{ "name": "a", "type": "STRING", "parameters": { "length": "5" } }]))
            .contains("Length of a must be a finite number")
    );
    assert!(
        t(json!([{ "name": "first-name", "type": "TEXT" }]))
            .contains("Field name must be a valid Rust identifier")
    );
    assert!(
        t(json!([{ "name": "a", "type": "TEXT", "constraints": { "maxLength": 3 } }]))
            .contains("Unsupported constraint: maxLength for field a")
    );
    assert!(
        t(json!([{ "name": "a", "type": "TEXT", "constraints": { "nullable": "yes" } }]))
            .contains("Invalid value for nullable constraint of field a")
    );
    assert!(
        t(json!([{ "name": "a", "type": "TEXT", "constraints": { "min": 1 } }]))
            .contains("min and max constraints require a numeric type")
    );
    assert!(
        t(json!([{ "name": "a", "type": "INT32", "constraints": { "max": "9" } }]))
            .contains("Max of a must be a finite number")
    );
    assert!(t(json!([{ "name": "a", "type": "ARRAY", "parameters": { "items": { "type": "TEXT" } }, "constraints": { "regex": "x" } }])).contains("regex constraint is not supported for ARRAY field a"));
    assert!(
        t(json!([{ "name": "a", "type": "user_db_model" }])).contains("Unsupported field type")
    );
    let rule = |rule: Value| {
        RustBridge::default().to_target(&Model::from_json(&json!({ "metadata": { "name": "T" }, "fields": [{ "name": "a", "type": "INT32" }, { "name": "b", "type": "INT64" }],
            "constraints": [{ "name": "c", "type": "check", "rule": rule }] })).unwrap()).unwrap_err().to_string()
    };
    assert!(
        rule(json!({ "field": "x", "op": "<", "value": 1 }))
            .contains("Unknown field x in constraint c of T")
    );
    assert!(
        rule(json!({ "field": "a", "op": "<", "value": 1, "otherField": "a" }))
            .contains("exactly one of value or otherField")
    );
    assert!(
        rule(json!({ "field": "a", "op": "<", "otherField": "b" })).contains("different types")
    );
    assert!(rule(json!({ "field": "a", "op": "<", "value": "x" })).contains("does not fit"));
    assert!(Model::from_json(&json!({ "metadata": { "name": "T" }, "fields": [], "constraints": [{ "name": "c", "type": "check" }] }))
        .map(|m| RustBridge::default().to_target(&m).unwrap_err().to_string()).unwrap().contains("has no rule"));
    assert!(
        RustBridge::default()
            .to_model(&String::new())
            .unwrap_err()
            .to_string()
            .contains("not supported")
    );
    let two = ModelSet::from_json(&[
        json!({ "metadata": { "name": "A b" }, "fields": [] }),
        json!({ "metadata": { "name": "AB" }, "fields": [] }),
    ])
    .unwrap();
    assert!(
        RustSetBridge::default()
            .to_target(&two)
            .unwrap_err()
            .to_string()
            .contains("would both be the Rust type AB")
    );
}
