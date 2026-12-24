use std::collections::HashMap;
use std::sync::LazyLock;

use model_algebra_common::{Model, Op, RANGE_ITEM_TYPES, Rule, TableConstraintType};
use regex::Regex;
use serde_json::{Map, Value};

use crate::{DateTypes, DecimalType, Error, RustBridgeOptions, UuidType};

static IDENTIFIER: LazyLock<Regex> =
    LazyLock::new(|| Regex::new("^[A-Za-z_][A-Za-z0-9_]*$").unwrap());
static TYPE_WORD_SEPARATOR: LazyLock<Regex> =
    LazyLock::new(|| Regex::new("[^A-Za-z0-9_]+").unwrap());
static VARIANT_WORD_SEPARATOR: LazyLock<Regex> =
    LazyLock::new(|| Regex::new("[^A-Za-z0-9]+").unwrap());

const CHECKED_CONSTRAINTS: &[&str] = &["nullable", "min", "max", "enum", "regex"];
// Constraints that need other objects or the database to check, or that describe storage only
const UNCHECKED_CONSTRAINTS: &[&str] = &[
    "primaryKey",
    "unique",
    "foreignKey",
    "foreign_key",
    "identity",
    "default",
    "required",
];

const KEYWORDS: &[&str] = &[
    "as", "async", "await", "break", "const", "continue", "crate", "dyn", "else", "enum", "extern",
    "false", "fn", "for", "gen", "if", "impl", "in", "let", "loop", "match", "mod", "move", "mut",
    "pub", "ref", "return", "self", "Self", "static", "struct", "super", "trait", "true", "type",
    "unsafe", "use", "where", "while", "abstract", "become", "box", "do", "final", "macro",
    "override", "priv", "try", "typeof", "unsized", "virtual", "yield",
];

/// How a Rust type behaves in the checks validate() makes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Integer,
    Float,
    /// String values: STRING, TEXT, UUID as String, DURATION, dates as strings
    Text,
    /// Decimal numbers as strings
    DecimalText,
    /// chrono types
    Date,
    Other,
}

struct FieldInfo {
    /// Name in the model and in JSON.
    name: String,
    /// Name of the Rust field.
    ident: String,
    /// Rust type without Option.
    rust_type: String,
    kind: Kind,
    nullable: bool,
    description: Option<String>,
    model_type: String,
    parameters: Map<String, Value>,
    constraints: Map<String, Value>,
}

/// Model name to a type name: "User db model" -> "UserDbModel"; names that are already PascalCase are kept.
pub fn type_name(name: &str, what: &str) -> Result<String, Error> {
    let name: String = TYPE_WORD_SEPARATOR
        .split(name)
        .filter(|w| !w.is_empty())
        .map(capitalize)
        .collect();
    identifier(&name, what)
}

fn capitalize(word: &str) -> String {
    let mut chars = word.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

fn identifier(name: &str, what: &str) -> Result<String, Error> {
    if !IDENTIFIER.is_match(name) {
        return Err(Error::Invalid(format!(
            "{what} must be a valid Rust identifier, got {name:?}"
        )));
    }
    Ok(name.to_string())
}

/// camelCase to snake_case: "userName" -> "user_name"; keywords become raw identifiers.
pub fn field_ident(name: &str) -> String {
    let mut snake = String::new();
    let chars: Vec<char> = name.chars().collect();
    for (i, c) in chars.iter().enumerate() {
        if c.is_ascii_uppercase() {
            let after_lower =
                i > 0 && (chars[i - 1].is_ascii_lowercase() || chars[i - 1].is_ascii_digit());
            let before_lower = i > 0
                && chars.get(i + 1).is_some_and(|n| n.is_ascii_lowercase())
                && chars[i - 1].is_ascii_uppercase();
            if after_lower || before_lower {
                snake.push('_');
            }
            snake.push(c.to_ascii_lowercase());
        } else {
            snake.push(*c);
        }
    }
    if KEYWORDS.contains(&snake.as_str()) {
        if ["self", "Self", "super", "crate"].contains(&snake.as_str()) {
            format!("{snake}_")
        } else {
            format!("r#{snake}")
        }
    } else {
        snake
    }
}

/// Name of a variant of a generated enum: "in progress" -> InProgress, "2x" -> V2x.
fn variant_name(value: &str) -> String {
    let name: String = VARIANT_WORD_SEPARATOR
        .split(value)
        .filter(|w| !w.is_empty())
        .map(|w| capitalize(&w.to_lowercase()))
        .collect();
    if name.is_empty() || name.starts_with(|c: char| c.is_ascii_digit()) {
        format!("V{name}")
    } else {
        name
    }
}

/// A string literal: raw when that is simpler.
fn string_literal(text: &str) -> String {
    format!("{text:?}")
}

fn raw_string_literal(text: &str) -> String {
    let mut hashes = String::from("#");
    while text.contains(&format!("\"{hashes}")) {
        hashes.push('#');
    }
    format!("r{hashes}\"{text}\"{hashes}")
}

fn doc_comment(text: Option<&str>, indent: &str) -> Vec<String> {
    match text {
        None => Vec::new(),
        Some(text) => text
            .lines()
            .map(|line| {
                format!(
                    "{indent}///{}{line}",
                    if line.is_empty() { "" } else { " " }
                )
            })
            .collect(),
    }
}

fn finite_number(value: &Value, what: &str) -> Result<f64, Error> {
    match value.as_f64() {
        Some(n) if n.is_finite() => Ok(n),
        _ => Err(Error::Invalid(format!(
            "{what} must be a finite number, got {value}"
        ))),
    }
}

fn number_text(n: f64) -> String {
    if n.fract() == 0.0 && n.abs() < 1e15 {
        format!("{}", n as i64)
    } else {
        format!("{n}")
    }
}

/// Error message text of a value as JSON shows it, e.g. "a" or 5.
fn json_text(value: &Value) -> String {
    value.to_string()
}

pub(crate) struct Generator<'a> {
    pub options: &'a RustBridgeOptions,
    /// Name of the type of the model being generated, for references to itself.
    own: String,
    /// Extra types the fields need (enums of ENUM and UNION types), in order.
    types: Vec<String>,
    /// Statics of regular expressions.
    statics: Vec<String>,
}

impl<'a> Generator<'a> {
    pub fn new(options: &'a RustBridgeOptions) -> Self {
        Generator {
            options,
            own: String::new(),
            types: Vec::new(),
            statics: Vec::new(),
        }
    }

    pub fn model(&mut self, model: &Model) -> Result<String, Error> {
        let name = type_name(&model.metadata.name, "Model name")?;
        self.own = name.clone();
        self.types.clear();
        self.statics.clear();
        let mut fields = Vec::new();
        for field in &model.fields {
            fields.push(self.field_info(&name, field)?);
        }
        let mut parts = Vec::new();
        let structure = self.struct_code(model, &name, &fields);
        let validate = if self.options.validate {
            Some(self.validate_code(model, &name, &fields)?)
        } else {
            None
        };
        parts.append(&mut self.types);
        parts.append(&mut self.statics);
        parts.push(structure);
        if let Some(validate) = validate {
            parts.push(validate);
        }
        if self.options.builder {
            parts.push(self.builder_code(&name, &fields)?);
        }
        Ok(parts.join("\n\n") + "\n")
    }

    fn field_info(
        &mut self,
        owner: &str,
        field: &model_algebra_common::Field,
    ) -> Result<FieldInfo, Error> {
        let name = identifier(&field.name, "Field name")?;
        for key in field.constraints.keys() {
            if !CHECKED_CONSTRAINTS.contains(&key.as_str())
                && !UNCHECKED_CONSTRAINTS.contains(&key.as_str())
            {
                return Err(Error::Invalid(format!(
                    "Unsupported constraint: {key} for field {name}"
                )));
            }
        }
        let nullable = match field.constraints.get("nullable") {
            None => false,
            Some(Value::Bool(b)) => *b,
            Some(other) => {
                return Err(Error::Invalid(format!(
                    "Invalid value for nullable constraint of field {name}: {other}. Expected true or false."
                )));
            }
        };
        let parameters = field.parameters.clone().unwrap_or_default();
        let enum_name = format!("{owner}{}", capitalize(&name));
        let (rust_type, kind) = self.rust_type(&field.kind, &parameters, &name, &enum_name)?;
        Ok(FieldInfo {
            ident: field_ident(&name),
            name,
            rust_type,
            kind,
            nullable,
            description: field.description.clone(),
            model_type: field.kind.clone(),
            parameters,
            constraints: field.constraints.clone(),
        })
    }

    fn derives(&self, base: &str) -> String {
        let mut derives = base.to_string();
        for extra in &self.options.derives {
            derives.push_str(", ");
            derives.push_str(extra);
        }
        format!("#[derive({derives})]")
    }

    /// The Rust type of a model type, and how it is checked. `type_name` names the enum an ENUM or UNION needs.
    fn rust_type(
        &mut self,
        kind: &str,
        params: &Map<String, Value>,
        field: &str,
        type_name_hint: &str,
    ) -> Result<(String, Kind), Error> {
        let dates = self.options.dates;
        let chrono = |t: &str| (format!("chrono::{t}"), Kind::Date);
        Ok(match kind {
            "INT16" => ("i16".into(), Kind::Integer),
            "INT32" | "integer" => ("i32".into(), Kind::Integer),
            "INT64" => ("i64".into(), Kind::Integer),
            "FLOAT32" => ("f32".into(), Kind::Float),
            "FLOAT64" | "number" => ("f64".into(), Kind::Float),
            "DECIMAL" => match self.options.decimal {
                DecimalType::F64 => ("f64".into(), Kind::Float),
                DecimalType::String => ("String".into(), Kind::DecimalText),
            },
            "string" | "STRING" | "TEXT" | "DURATION" => ("String".into(), Kind::Text),
            "UUID" => match self.options.uuid {
                UuidType::String => ("String".into(), Kind::Text),
                UuidType::Uuid => ("uuid::Uuid".into(), Kind::Other),
            },
            "boolean" | "BOOLEAN" => ("bool".into(), Kind::Other),
            "BYTES" => ("Vec<u8>".into(), Kind::Other),
            "date" | "DATE" | "TIME" | "DATETIME" | "TIMESTAMP" | "TIMESTAMP_TZ"
                if dates == DateTypes::String =>
            {
                ("String".into(), Kind::Text)
            }
            "date" | "DATE" => chrono("NaiveDate"),
            "TIME" => chrono("NaiveTime"),
            "DATETIME" | "TIMESTAMP" => chrono("NaiveDateTime"),
            "TIMESTAMP_TZ" => ("chrono::DateTime<chrono::Utc>".into(), Kind::Date),
            "JSON" => ("serde_json::Value".into(), Kind::Other),
            "object" => (
                "serde_json::Map<String, serde_json::Value>".into(),
                Kind::Other,
            ),
            "array" => ("Vec<serde_json::Value>".into(), Kind::Other),
            "OBJECT" => match params.get("ref") {
                None => (
                    "serde_json::Map<String, serde_json::Value>".into(),
                    Kind::Other,
                ),
                Some(r) => {
                    let r = r.as_str().ok_or_else(|| {
                        Error::Invalid(format!(
                            "Reference of field {field} must be a string, got {r}"
                        ))
                    })?;
                    let name = type_name(r, &format!("Reference of field {field}"))?;
                    // A model holding itself needs indirection
                    let name = if name == self.own {
                        format!("Box<{name}>")
                    } else {
                        name
                    };
                    (name, Kind::Other)
                }
            },
            "ENUM" => {
                let values = enum_values(params, field)?;
                self.enum_type(type_name_hint, &values);
                (type_name_hint.to_string(), Kind::Other)
            }
            "UNION" => {
                let options = match params.get("oneOf").and_then(Value::as_array) {
                    Some(options) if !options.is_empty() => options.clone(),
                    _ => {
                        return Err(Error::Invalid(format!(
                            "UNION field {field} requires non-empty parameters.oneOf"
                        )));
                    }
                };
                let mut variants: Vec<(String, String)> = Vec::new();
                for (i, option) in options.iter().enumerate() {
                    let option_kind = option.get("type").and_then(Value::as_str).unwrap_or("");
                    let option_params = option
                        .get("parameters")
                        .and_then(Value::as_object)
                        .cloned()
                        .unwrap_or_default();
                    let (rust_type, _) = self.rust_type(
                        option_kind,
                        &option_params,
                        field,
                        &format!("{type_name_hint}{}", i + 1),
                    )?;
                    let mut variant = variant_name(option_kind);
                    if variants.iter().any(|(v, _)| *v == variant) {
                        variant = format!("{variant}{}", i + 1);
                    }
                    variants.push((variant, rust_type));
                }
                let mut lines = vec![
                    format!("/// Values of {field}: one of {} types.", variants.len()),
                    self.derives("Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize"),
                    "#[serde(untagged)]".into(),
                    format!("pub enum {type_name_hint} {{"),
                ];
                lines.extend(variants.iter().map(|(v, t)| format!("    {v}({t}),")));
                lines.push("}".into());
                self.types.push(lines.join("\n"));
                (type_name_hint.to_string(), Kind::Other)
            }
            "ARRAY" => {
                let Some(items) = params
                    .get("items")
                    .filter(|i| i.get("type").and_then(Value::as_str).is_some())
                else {
                    return Err(Error::Invalid(format!(
                        "ARRAY field {field} requires parameters.items with a type"
                    )));
                };
                let item_params = items
                    .get("parameters")
                    .and_then(Value::as_object)
                    .cloned()
                    .unwrap_or_default();
                let (item, _) = self.rust_type(
                    items["type"].as_str().unwrap(),
                    &item_params,
                    field,
                    &format!("{type_name_hint}Item"),
                )?;
                (format!("Vec<{item}>"), Kind::Other)
            }
            "RANGE" => {
                let items = params.get("items");
                let item_type = items
                    .and_then(|i| i.get("type"))
                    .and_then(Value::as_str)
                    .filter(|t| RANGE_ITEM_TYPES.contains(t))
                    .ok_or_else(|| {
                        Error::Invalid(format!(
                            "RANGE field {field} requires parameters.items with a numeric or date type"
                        ))
                    })?;
                let (item, kind) = self.rust_type(item_type, &Map::new(), field, type_name_hint)?;
                if kind == Kind::DecimalText {
                    // "10" < "9" as text
                    return Err(Error::Invalid(format!(
                        "RANGE field {field} of DECIMAL requires decimals as f64: text has another order"
                    )));
                }
                (format!("{}<{item}>", self.options.range_type), Kind::Other)
            }
            other => {
                return Err(Error::Invalid(format!(
                    "Unsupported field type: {other} for field {field}"
                )));
            }
        })
    }

    fn enum_type(&mut self, name: &str, values: &[String]) {
        let mut lines = vec![
            self.derives(
                "Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize",
            ),
            format!("pub enum {name} {{"),
        ];
        let mut used: Vec<String> = Vec::new();
        for (i, value) in values.iter().enumerate() {
            let mut variant = variant_name(value);
            if used.contains(&variant) {
                variant = format!("{variant}{}", i + 1);
            }
            lines.push(format!("    #[serde(rename = {})]", string_literal(value)));
            lines.push(format!("    {variant},"));
            used.push(variant);
        }
        lines.push("}".into());
        let variants = used
            .iter()
            .map(|v| format!("{name}::{v}"))
            .collect::<Vec<_>>()
            .join(", ");
        let texts = values
            .iter()
            .map(|v| string_literal(v))
            .collect::<Vec<_>>()
            .join(", ");
        lines.push(String::new());
        lines.push(format!("impl {name} {{"));
        lines.push(format!(
            "    pub const ALL: [{name}; {}] = [{variants}];",
            values.len()
        ));
        lines.push(String::new());
        lines.push("    /// The value as the model and JSON write it.".into());
        lines.push("    pub fn as_str(self) -> &'static str {".into());
        lines.push(format!(
            "        const TEXTS: [&str; {}] = [{texts}];",
            values.len()
        ));
        lines.push("        TEXTS[self as usize]".into());
        lines.push("    }".into());
        lines.push("}".into());
        self.types.push(lines.join("\n"));
    }

    fn field_type(field: &FieldInfo) -> String {
        if field.nullable {
            format!("Option<{}>", field.rust_type)
        } else {
            field.rust_type.clone()
        }
    }

    fn struct_code(&self, model: &Model, name: &str, fields: &[FieldInfo]) -> String {
        let mut lines = doc_comment(model.metadata.description.as_deref(), "");
        lines.push(self.derives("Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize"));
        lines.push(format!("pub struct {name} {{"));
        for field in fields {
            lines.extend(doc_comment(field.description.as_deref(), "    "));
            let json_name = field.ident.trim_start_matches("r#");
            if json_name != field.name {
                lines.push(format!(
                    "    #[serde(rename = {})]",
                    string_literal(&field.name)
                ));
            }
            if field.nullable {
                lines.push("    #[serde(default)]".into());
            }
            lines.push(format!(
                "    pub {}: {},",
                field.ident,
                Self::field_type(field)
            ));
        }
        lines.push("}".into());
        lines.join("\n")
    }

    fn validate_code(
        &mut self,
        model: &Model,
        name: &str,
        fields: &[FieldInfo],
    ) -> Result<String, Error> {
        let mut body = Vec::new();
        for field in fields {
            let checks = self.violations(name, field)?;
            if checks.is_empty() {
                continue;
            }
            if field.nullable {
                for (condition, message) in checks {
                    body.push(format!(
                        "        if self.{}.as_ref().is_some_and(|value| {condition}) {{",
                        field.ident
                    ));
                    body.push(format!(
                        "            errors.push({}.to_string());",
                        string_literal(&message)
                    ));
                    body.push("        }".into());
                }
                continue;
            }
            body.push("        {".into());
            body.push(format!("            let value = &self.{};", field.ident));
            for (condition, message) in checks {
                body.push(format!("            if {condition} {{"));
                body.push(format!(
                    "                errors.push({}.to_string());",
                    string_literal(&message)
                ));
                body.push("            }".into());
            }
            body.push("        }".into());
        }
        body.extend(self.rule_checks(model, fields)?);
        let mut lines = vec![
            format!("impl {name} {{"),
            "    /// Returns constraint violations; an empty list means the value is valid.".into(),
            "    pub fn validate(&self) -> Vec<String> {".into(),
        ];
        if body.is_empty() {
            lines.push("        Vec::new()".into());
        } else {
            lines.push("        let mut errors = Vec::new();".into());
            lines.extend(body);
            lines.push("        errors".into());
        }
        lines.push("    }".into());
        if self.options.builder {
            lines.push(String::new());
            lines.push(format!("    /// Builds a {name} field by field."));
            lines.push(format!(
                "    pub fn builder() -> {name}{} {{",
                self.options.builder_suffix
            ));
            lines.push(format!(
                "        {name}{}::default()",
                self.options.builder_suffix
            ));
            lines.push("    }".into());
        }
        lines.push("}".into());
        Ok(lines.join("\n"))
    }

    /// Checks of a field: (condition true when violated, message). `value` is a reference to the value.
    fn violations(
        &mut self,
        owner: &str,
        field: &FieldInfo,
    ) -> Result<Vec<(String, String)>, Error> {
        let name = &field.name;
        let c = &field.constraints;
        let mut checks = Vec::new();
        if field.model_type == "STRING"
            && let Some(length) = field.parameters.get("length")
        {
            let length = number_text(finite_number(length, &format!("Length of {name}"))?);
            checks.push((
                format!("value.chars().count() > {length}"),
                format!("{name} must be at most {length} characters"),
            ));
        }

        if (c.contains_key("min") || c.contains_key("max"))
            && !matches!(field.kind, Kind::Integer | Kind::Float | Kind::DecimalText)
        {
            return Err(Error::Invalid(format!(
                "min and max constraints require a numeric type, field {name} has type {}",
                field.model_type
            )));
        }
        for (key, what, op, words) in [
            ("min", "Min", "<", "at least"),
            ("max", "Max", ">", "at most"),
        ] {
            if let Some(limit) = c.get(key) {
                let limit = finite_number(limit, &format!("{what} of {name}"))?;
                checks.push((
                    Self::compare_number(field.kind, &field.rust_type, op, limit),
                    format!("{name} must be {words} {}", number_text(limit)),
                ));
            }
        }

        if let Some(allowed) = c.get("enum") {
            let Some(values) = allowed.as_array().filter(|v| !v.is_empty()) else {
                return Err(Error::Invalid(format!(
                    "enum constraint of field {name} must be a non-empty array"
                )));
            };
            let description = values.iter().map(json_text).collect::<Vec<_>>().join(", ");
            let is_array = field.model_type == "ARRAY";
            let item_kind = if is_array {
                let items = field.parameters.get("items");
                let item_type = items
                    .and_then(|i| i.get("type"))
                    .and_then(Value::as_str)
                    .unwrap_or("");
                let item_params = items
                    .and_then(|i| i.get("parameters"))
                    .and_then(Value::as_object)
                    .cloned()
                    .unwrap_or_default();
                let mut scratch = Generator::new(self.options);
                let (rust_type, kind) =
                    scratch.rust_type(item_type, &item_params, name, "Unused")?;
                (kind, rust_type)
            } else {
                (field.kind, field.rust_type.clone())
            };
            let list = Self::allowed_list(item_kind.0, &item_kind.1, values, name)?;
            let item = |v: &str| match item_kind.0 {
                Kind::Text | Kind::DecimalText => format!("{v}.as_str()"),
                _ => format!("*{v}"),
            };
            checks.push(if is_array {
                (
                    format!(
                        "!value.iter().all(|item| {list}.contains(&{}))",
                        item("item")
                    ),
                    format!("{name} may only contain {description}"),
                )
            } else {
                (
                    format!("!{list}.contains(&{})", item("value")),
                    format!("{name} must be one of {description}"),
                )
            });
        }

        if let Some(regex) = c.get("regex") {
            if field.model_type == "ARRAY" {
                return Err(Error::Invalid(format!(
                    "regex constraint is not supported for ARRAY field {name}"
                )));
            }
            let Some(pattern) = regex.as_str() else {
                return Err(Error::Invalid(format!("Regex of {name} must be a string")));
            };
            if field.kind != Kind::Text {
                return Err(Error::Invalid(format!(
                    "regex constraint requires a string type, field {name} has type {}",
                    field.model_type
                )));
            }
            Regex::new(pattern)
                .map_err(|e| Error::Invalid(format!("Regex of {name} is not valid: {e}")))?;
            let static_name = format!(
                "{}_{}_PATTERN",
                field_ident(owner).to_uppercase(),
                field.ident.trim_start_matches("r#").to_uppercase()
            );
            self.statics.push(format!(
                "static {static_name}: std::sync::LazyLock<regex::Regex> =\n    std::sync::LazyLock::new(|| regex::Regex::new({}).unwrap());",
                raw_string_literal(pattern)
            ));
            checks.push((
                format!("!{static_name}.is_match(value)"),
                format!("{name} must match {pattern}"),
            ));
        }
        Ok(checks)
    }

    /// Condition comparing `value` (a reference) with a number.
    fn compare_number(kind: Kind, rust_type: &str, op: &str, limit: f64) -> String {
        match kind {
            Kind::Integer if limit.fract() == 0.0 => format!("*value {op} {}", number_text(limit)),
            Kind::Integer => format!("(*value as f64) {op} {limit:?}"),
            Kind::Float => format!(
                "*value {op} {}{}",
                float_text(limit),
                if rust_type == "f32" { "_f32" } else { "" }
            ),
            // Decimals as text: compared as numbers; text that is not a number fails
            _ => {
                let within = if op == "<" { ">=" } else { "<=" };
                format!(
                    "!value.parse::<f64>().is_ok_and(|number| number {within} {})",
                    float_text(limit)
                )
            }
        }
    }

    fn allowed_list(
        kind: Kind,
        rust_type: &str,
        values: &[Value],
        name: &str,
    ) -> Result<String, Error> {
        let items: Result<Vec<String>, Error> = values
            .iter()
            .map(|v| match (kind, v) {
                (Kind::Text | Kind::DecimalText, Value::String(s)) => Ok(string_literal(s)),
                (Kind::Integer, Value::Number(n)) if n.is_i64() => {
                    Ok(format!("{n}{}", suffix(rust_type)))
                }
                (Kind::Float, Value::Number(n)) => Ok(format!(
                    "{}{}",
                    float_text(n.as_f64().unwrap()),
                    suffix(rust_type)
                )),
                _ => Err(Error::Invalid(format!(
                    "enum constraint of field {name}: {v} does not fit the type of the field"
                ))),
            })
            .collect();
        Ok(format!("[{}]", items?.join(", ")))
    }

    /// Checks for model-level check constraints; primaryKey and unique need other objects and are not checked.
    fn rule_checks(&self, model: &Model, fields: &[FieldInfo]) -> Result<Vec<String>, Error> {
        let mut lines = Vec::new();
        for constraint in &model.constraints {
            if constraint.kind != TableConstraintType::Check {
                continue;
            }
            let model_name = &model.metadata.name;
            let place = format!("constraint {} of {model_name}", constraint.name);
            let Some(rule) = &constraint.rule else {
                return Err(Error::Invalid(format!(
                    "Check constraint {} of {model_name} has no rule",
                    constraint.name
                )));
            };
            let message = format!("{} failed: {}", constraint.name, rule_text(rule));
            lines.push(format!(
                "        if {} {{",
                self.rule_violation(rule, fields, &place)?
            ));
            lines.push(format!(
                "            errors.push({}.to_string());",
                string_literal(&message)
            ));
            lines.push("        }".into());
        }
        Ok(lines)
    }

    /// Condition true when the rule is broken. Fields that are null do not break it: the field checks report them.
    fn rule_violation(
        &self,
        rule: &Rule,
        fields: &[FieldInfo],
        place: &str,
    ) -> Result<String, Error> {
        let (op, broken) = match rule.op {
            Op::Eq => ("==", "!="),
            Op::Ne => ("!=", "=="),
            Op::Lt => ("<", ">="),
            Op::Lte => ("<=", ">"),
            Op::Gt => (">", "<="),
            Op::Gte => (">=", "<"),
        };
        if rule.value.is_some() == rule.other_field.is_some() {
            return Err(Error::Invalid(format!(
                "Rule in {place} must have exactly one of value or otherField"
            )));
        }
        if rule.value == Some(Value::Null) {
            return Err(Error::Invalid(format!(
                "Rule in {place} cannot compare with null; use the nullable constraint"
            )));
        }
        let find = |name: &str| {
            fields
                .iter()
                .find(|f| f.name == name)
                .ok_or_else(|| Error::Invalid(format!("Unknown field {name} in {place}")))
        };
        let field = find(&rule.field)?;
        if field.model_type == "RANGE" {
            return Err(Error::Invalid(format!(
                "Rule in {place} cannot compare RANGE field {}",
                field.name
            )));
        }
        if let Some(other) = &rule.other_field {
            let other = find(other)?;
            if other.rust_type != field.rust_type {
                return Err(Error::Invalid(format!(
                    "Rule in {place} compares {} and {}, which have different types",
                    field.name, other.name
                )));
            }
            let (a, b) = (&field.ident, &other.ident);
            return Ok(match (field.nullable, other.nullable) {
                (false, false) => format!("self.{a} {broken} self.{b}"),
                (true, true) => format!(
                    "matches!((&self.{a}, &self.{b}), (Some(left), Some(right)) if left {broken} right)"
                ),
                (true, false) => format!(
                    "matches!((&self.{a}, &self.{b}), (Some(left), right) if left {broken} right)"
                ),
                (false, true) => format!(
                    "matches!((&self.{a}, &self.{b}), (left, Some(right)) if left {broken} right)"
                ),
            });
        }
        // The value compared: *left and left of the bound reference, or the field itself
        let (value, place_of) = if field.nullable {
            ("*left".to_string(), "left".to_string())
        } else {
            (
                format!("self.{}", field.ident),
                format!("self.{}", field.ident),
            )
        };
        let literal = rule.value.as_ref().unwrap();
        let condition = match (field.kind, literal) {
            (Kind::Integer, Value::Number(n)) if n.is_i64() => format!("{value} {broken} {n}"),
            (Kind::Integer, Value::Number(n)) => format!(
                "({value} as f64) {broken} {}",
                float_text(n.as_f64().unwrap())
            ),
            (Kind::Float, Value::Number(n)) => {
                format!(
                    "{value} {broken} {}{}",
                    float_text(n.as_f64().unwrap()),
                    suffix(&field.rust_type)
                )
            }
            (Kind::DecimalText, Value::Number(n)) => {
                format!(
                    "!{place_of}.parse::<f64>().is_ok_and(|number| number {op} {})",
                    float_text(n.as_f64().unwrap())
                )
            }
            (Kind::Text, Value::String(s)) => {
                format!("{place_of}.as_str() {broken} {}", string_literal(s))
            }
            (Kind::Date, Value::String(s)) => {
                // A literal that is not a date of the type breaks the rule
                format!(
                    "!{}.parse::<{}>().is_ok_and(|right| {value} {op} right)",
                    string_literal(s),
                    field.rust_type
                )
            }
            (Kind::Other, Value::Bool(b))
                if field.rust_type == "bool" && matches!(rule.op, Op::Eq | Op::Ne) =>
            {
                if (rule.op == Op::Eq) == *b {
                    format!("!{value}")
                } else {
                    value.clone()
                }
            }
            _ => {
                return Err(Error::Invalid(format!(
                    "Rule in {place} compares field {} of type {} with {literal}, which does not fit",
                    field.name, field.model_type
                )));
            }
        };
        Ok(if field.nullable {
            format!(
                "self.{}.as_ref().is_some_and(|left| {condition})",
                field.ident
            )
        } else {
            condition
        })
    }

    fn builder_code(&self, name: &str, fields: &[FieldInfo]) -> Result<String, Error> {
        let builder = identifier(
            &format!("{name}{}", self.options.builder_suffix),
            "Builder name",
        )?;
        let mut lines = vec![
            format!("/// Builds a {name} field by field; fields that may be null default to None."),
            "#[derive(Debug, Clone, Default)]".into(),
            format!("pub struct {builder} {{"),
        ];
        for field in fields {
            let stored = if field.nullable {
                Self::field_type(field)
            } else {
                format!("Option<{}>", field.rust_type)
            };
            lines.push(format!("    {}: {stored},", field.ident));
        }
        lines.push("}".into());
        lines.push(String::new());
        lines.push(format!("impl {builder} {{"));
        for field in fields {
            let plain = field.ident.trim_start_matches("r#");
            let setter = if ["new", "build", "missing", "default"].contains(&plain) {
                format!("set_{plain}")
            } else {
                field.ident.clone()
            };
            let (parameter, stored) = match (field.nullable, field.rust_type.as_str()) {
                (false, "String") => ("impl Into<String>".to_string(), "Some(value.into())"),
                (false, _) => (field.rust_type.clone(), "Some(value)"),
                (true, _) => (Self::field_type(field), "value"),
            };
            lines.push(format!(
                "    pub fn {setter}(mut self, value: {parameter}) -> Self {{"
            ));
            lines.push(format!("        self.{} = {stored};", field.ident));
            lines.push("        self".into());
            lines.push("    }".into());
            lines.push(String::new());
        }
        let required: Vec<&FieldInfo> = fields.iter().filter(|f| !f.nullable).collect();
        lines.push("    /// Required fields that are not set yet.".into());
        lines.push("    pub fn missing(&self) -> Vec<&'static str> {".into());
        if required.is_empty() {
            lines.push("        Vec::new()".into());
        } else {
            lines.push("        let mut missing = Vec::new();".into());
            for field in &required {
                lines.push(format!("        if self.{}.is_none() {{", field.ident));
                lines.push(format!(
                    "            missing.push({});",
                    string_literal(&field.name)
                ));
                lines.push("        }".into());
            }
            lines.push("        missing".into());
        }
        lines.push("    }".into());
        lines.push(String::new());
        lines.push(format!("    /// Builds the {name}; fails with the names of the required fields that are missing."));
        lines.push(format!(
            "    pub fn build(self) -> Result<{name}, String> {{"
        ));
        if !required.is_empty() {
            lines.push("        let missing = self.missing();".into());
            lines.push("        if !missing.is_empty() {".into());
            lines.push(format!("            return Err(format!(\"Cannot build {name}, missing: {{}}\", missing.join(\", \")));"));
            lines.push("        }".into());
        }
        lines.push(format!("        Ok({name} {{"));
        for field in fields {
            if field.nullable {
                lines.push(format!(
                    "            {}: self.{},",
                    field.ident, field.ident
                ));
            } else {
                lines.push(format!(
                    "            {}: self.{}.expect(\"checked by missing()\"),",
                    field.ident, field.ident
                ));
            }
        }
        lines.push("        })".into());
        lines.push("    }".into());
        lines.push("}".into());
        Ok(lines.join("\n"))
    }
}

fn float_text(n: f64) -> String {
    format!("{n:?}")
}

fn suffix(rust_type: &str) -> &'static str {
    match rust_type {
        "f32" => "_f32",
        _ => "",
    }
}

fn enum_values(params: &Map<String, Value>, field: &str) -> Result<Vec<String>, Error> {
    match params.get("values").and_then(Value::as_array) {
        Some(values) if !values.is_empty() && values.iter().all(Value::is_string) => Ok(values
            .iter()
            .map(|v| v.as_str().unwrap().to_string())
            .collect()),
        _ => Err(Error::Invalid(format!(
            "ENUM field {field} requires parameters.values with at least one string"
        ))),
    }
}

fn rule_text(rule: &Rule) -> String {
    let other = match &rule.other_field {
        Some(other) => other.clone(),
        None => rule.value.as_ref().map(json_text).unwrap_or_default(),
    };
    format!("{} {} {other}", rule.field, rule.op.symbol())
}

/// Names of the Rust types of the models, by model name, so callers can check references.
pub fn type_names(models: &[Model]) -> Result<HashMap<String, String>, Error> {
    models
        .iter()
        .map(|m| {
            Ok((
                m.metadata.name.clone(),
                type_name(&m.metadata.name, "Model name")?,
            ))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names() {
        assert_eq!(field_ident("userName"), "user_name");
        assert_eq!(field_ident("id"), "id");
        assert_eq!(field_ident("HTTPServer"), "http_server");
        assert_eq!(field_ident("int32Field"), "int32_field");
        assert_eq!(field_ident("type"), "r#type");
        assert_eq!(field_ident("self"), "self_");
        assert_eq!(variant_name("in progress"), "InProgress");
        assert_eq!(variant_name("ACTIVE"), "Active");
        assert_eq!(variant_name("2x"), "V2x");
        assert_eq!(raw_string_literal("a\"#b"), "r##\"a\"#b\"##");
        assert_eq!(raw_string_literal("^a$"), "r#\"^a$\"#");
        assert_eq!(type_name("User db model", "x").unwrap(), "UserDbModel");
    }
}
