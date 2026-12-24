# rust-bridge

Generates Rust from [model-algebra](https://github.com/model-algebra) models: a serde struct, a `validate()` method
checking the constraints of the model, and a builder. The Rust counterpart of typescript-bridge.

```rust
use model_algebra_common::{ModelBridge, ModelSetBridge};
use rust_bridge::{RustBridge, RustBridgeOptions, RustSetBridge};

let code = RustBridge::default().to_target(&model)?;     // one model
let module = RustSetBridge::default().to_target(&set)?;  // all models of a set, one module
```

For this model:

```json
{ "metadata": { "name": "User", "version": "1.0.0" },
  "fields": [
    { "name": "id", "type": "INT64", "constraints": { "primaryKey": true } },
    { "name": "email", "type": "STRING", "description": "Login", "parameters": { "length": 100 } },
    { "name": "age", "type": "INT16", "constraints": { "min": 0, "nullable": true } } ] }
```

it generates (the builder left out):

```rust
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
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
```

and `UserBuilder`: `User::builder().id(1).email("a@b.c").build()` returns `Err("Cannot build User, missing: …")`
while required fields are missing; `missing()` lists them.

The generated code uses fully qualified paths, needs no imports, compiles in edition 2021 and 2024, and is clippy-clean.
It needs `serde` (derive) and `serde_json`; `chrono` (serde) for dates; `regex` for `regex` constraints; `uuid`
(serde) with `UuidType::Uuid`.

## Types

| Model type | Rust |
|---|---|
| `INT16`, `INT32` / `integer`, `INT64` | `i16`, `i32`, `i64` |
| `FLOAT32`, `FLOAT64` / `number` | `f32`, `f64` |
| `DECIMAL` | `f64`, or `String` with `DecimalType::String` |
| `STRING`, `TEXT`, `DURATION` (ISO 8601), `string` | `String` |
| `UUID` | `String`, or `uuid::Uuid` |
| `BOOLEAN` | `bool` |
| `BYTES` | `Vec<u8>` |
| `DATE`, `TIME`, `DATETIME`/`TIMESTAMP`, `TIMESTAMP_TZ` | `chrono::NaiveDate`, `NaiveTime`, `NaiveDateTime`, `DateTime<Utc>`; or `String` with `DateTypes::String` |
| `ENUM` | a generated enum, e.g. `UserStatus`, with serde names of the values, `ALL` and `as_str()` |
| `UNION` | a generated `#[serde(untagged)]` enum with a variant per type |
| `OBJECT` | the struct of the referenced model (`Box` for the model itself) |
| `ARRAY` | `Vec` of the items' type |
| `RANGE` | `model_algebra_common::Range` of the type of the bounds, or another generic type with `range_type` |
| `JSON`, `object`, `array` | `serde_json::Value`, `Map`, `Vec<Value>` |

Fields are required unless `nullable: true`, which makes them `Option` (as in typescript-bridge). Field names become
snake_case with `#[serde(rename)]` to the model name; keywords become raw identifiers (`r#type`).

## What validate() checks

`STRING` length, `min`/`max` (numeric types), `enum` (for every item of arrays), `regex` (string types) and table
`check` rules (fields compared with each other or with a value; rules on fields that are null pass). Types enforce the
rest: integer ranges, ENUM values, valid dates, bounds of RANGE. `primaryKey`, `unique`, `foreignKey`, `identity`, `default` and
`required` need other records or the database and are not checked. Unknown constraints, constraints that don't fit
the field type and rules comparing different types are rejected when generating.

Options: `validate`, `builder`, `builder_suffix`, `dates`, `decimal`, `uuid`, `range_type`, extra `derives`.

## Tests

`cargo test` also writes the code of several models into a scratch crate with tests of the generated code, and runs
`cargo test` and `cargo clippy -D warnings` there (offline: serde, serde_json, chrono, regex and uuid must be in the
local cargo registry).
