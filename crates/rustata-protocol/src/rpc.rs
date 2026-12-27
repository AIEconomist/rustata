//! JSON-RPC 2.0 wire types and request decoding.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::{JSONRPC_VERSION, PROTOCOL_VERSION, codes};

/// A decoded JSON-RPC request. Every request must carry an `id`: notifications are not part
/// of protocol 1.0 (results are the only completion signal a client gets).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RpcRequest {
    pub jsonrpc: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub protocol_version: Option<String>,
    pub id: Value,
    pub method: String,
    #[serde(default, skip_serializing_if = "Value::is_null")]
    pub params: Value,
}

impl RpcRequest {
    /// A protocol 1.0 request with `params`.
    #[must_use]
    pub fn new(id: impl Into<Value>, method: impl Into<String>, params: Value) -> Self {
        Self {
            jsonrpc: JSONRPC_VERSION.to_string(),
            protocol_version: Some(PROTOCOL_VERSION.to_string()),
            id: id.into(),
            method: method.into(),
            params,
        }
    }
}

/// A JSON-RPC error object.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RpcError {
    pub code: i64,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data: Option<Value>,
}

impl RpcError {
    #[must_use]
    pub fn new(code: i64, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            data: None,
        }
    }

    #[must_use]
    pub fn with_data(mut self, data: Value) -> Self {
        self.data = Some(data);
        self
    }

    #[must_use]
    pub fn invalid_params(message: impl Into<String>) -> Self {
        Self::new(codes::INVALID_PARAMS, message)
    }

    #[must_use]
    pub fn internal(message: impl Into<String>) -> Self {
        Self::new(codes::INTERNAL_ERROR, message)
    }
}

/// A JSON-RPC response: exactly one of `result` / `error` is present.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RpcResponse {
    pub jsonrpc: String,
    pub protocol_version: String,
    pub id: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<RpcError>,
}

impl RpcResponse {
    #[must_use]
    pub fn success(id: Value, result: Value) -> Self {
        Self {
            jsonrpc: JSONRPC_VERSION.to_string(),
            protocol_version: PROTOCOL_VERSION.to_string(),
            id,
            result: Some(result),
            error: None,
        }
    }

    #[must_use]
    pub fn failure(id: Value, error: RpcError) -> Self {
        Self {
            jsonrpc: JSONRPC_VERSION.to_string(),
            protocol_version: PROTOCOL_VERSION.to_string(),
            id,
            result: None,
            error: Some(error),
        }
    }

    /// Serialize to compact JSON text.
    #[must_use]
    pub fn to_json(&self) -> String {
        serde_json::to_string(self).unwrap_or_else(|err| {
            format!(
                r#"{{"jsonrpc":"2.0","protocol_version":"{PROTOCOL_VERSION}","id":null,"error":{{"code":{},"message":"response serialization failed: {}"}}}}"#,
                codes::INTERNAL_ERROR,
                err.to_string().replace('"', "'")
            )
        })
    }

    /// Serialize to a JSON value.
    #[must_use]
    pub fn to_value(&self) -> Value {
        serde_json::to_value(self).unwrap_or(Value::Null)
    }
}

/// Decode JSON text into a request, or the error response the transport should return.
pub fn parse_request_text(text: &str) -> Result<RpcRequest, Box<RpcResponse>> {
    let value: Value = serde_json::from_str(text).map_err(|err| {
        Box::new(RpcResponse::failure(
            Value::Null,
            RpcError::new(codes::PARSE_ERROR, format!("parse error: {err}")),
        ))
    })?;
    parse_request_value(value)
}

/// Validate a decoded JSON value as a protocol 1.0 request.
pub fn parse_request_value(value: Value) -> Result<RpcRequest, Box<RpcResponse>> {
    let Value::Object(object) = value else {
        let message = if value.is_array() {
            "invalid request: batch requests are not supported"
        } else {
            "invalid request: expected a JSON object"
        };
        return Err(Box::new(RpcResponse::failure(
            Value::Null,
            RpcError::new(codes::INVALID_REQUEST, message),
        )));
    };
    let id = request_id(&object);
    let invalid = |message: &str| {
        Box::new(RpcResponse::failure(
            id.clone().unwrap_or(Value::Null),
            RpcError::new(
                codes::INVALID_REQUEST,
                format!("invalid request: {message}"),
            ),
        ))
    };
    if object.get("jsonrpc").and_then(Value::as_str) != Some(JSONRPC_VERSION) {
        return Err(invalid("\"jsonrpc\" must be \"2.0\""));
    }
    let Some(id) = id.clone() else {
        return Err(invalid(
            "\"id\" is required (notifications are not supported)",
        ));
    };
    let Some(method) = object.get("method").and_then(Value::as_str) else {
        return Err(invalid("\"method\" must be a string"));
    };
    let protocol_version = match object.get("protocol_version") {
        None | Some(Value::Null) => None,
        Some(Value::String(version)) => Some(version.clone()),
        Some(_) => return Err(invalid("\"protocol_version\" must be a string")),
    };
    if let Some(version) = &protocol_version
        && version != PROTOCOL_VERSION
    {
        return Err(Box::new(RpcResponse::failure(
            id,
            RpcError::new(
                codes::UNSUPPORTED_PROTOCOL_VERSION,
                format!("unsupported protocol_version {version:?}"),
            )
            .with_data(serde_json::json!({ "supported": [PROTOCOL_VERSION] })),
        )));
    }
    let params = object.get("params").cloned().unwrap_or(Value::Null);
    if !matches!(params, Value::Null | Value::Object(_)) {
        return Err(invalid("\"params\" must be an object when present"));
    }
    Ok(RpcRequest {
        jsonrpc: JSONRPC_VERSION.to_string(),
        protocol_version,
        id,
        method: method.to_string(),
        params,
    })
}

/// A valid JSON-RPC id is a string, a number or null; anything else is treated as absent.
fn request_id(object: &Map<String, Value>) -> Option<Value> {
    match object.get("id") {
        Some(id @ (Value::String(_) | Value::Number(_) | Value::Null)) => Some(id.clone()),
        _ => None,
    }
}

/// Typed accessors over a request's `params` object.
pub(crate) struct Params<'a> {
    object: Option<&'a Map<String, Value>>,
}

impl<'a> Params<'a> {
    pub(crate) fn new(params: &'a Value) -> Self {
        Self {
            object: params.as_object(),
        }
    }

    fn get(&self, key: &str) -> Option<&'a Value> {
        self.object
            .and_then(|object| object.get(key))
            .filter(|value| !value.is_null())
    }

    pub(crate) fn required_str(&self, key: &str) -> Result<&'a str, RpcError> {
        match self.get(key) {
            Some(Value::String(text)) => Ok(text),
            Some(_) => Err(RpcError::invalid_params(format!(
                "params.{key} must be a string"
            ))),
            None => Err(RpcError::invalid_params(format!(
                "params.{key} is required"
            ))),
        }
    }

    pub(crate) fn optional_str(&self, key: &str) -> Result<Option<&'a str>, RpcError> {
        match self.get(key) {
            Some(Value::String(text)) => Ok(Some(text)),
            Some(_) => Err(RpcError::invalid_params(format!(
                "params.{key} must be a string"
            ))),
            None => Ok(None),
        }
    }

    pub(crate) fn bool_or(&self, key: &str, default: bool) -> Result<bool, RpcError> {
        match self.get(key) {
            Some(Value::Bool(flag)) => Ok(*flag),
            Some(_) => Err(RpcError::invalid_params(format!(
                "params.{key} must be a boolean"
            ))),
            None => Ok(default),
        }
    }

    pub(crate) fn u64_or(&self, key: &str, default: u64) -> Result<u64, RpcError> {
        match self.get(key) {
            Some(value) => value.as_u64().ok_or_else(|| {
                RpcError::invalid_params(format!("params.{key} must be a non-negative integer"))
            }),
            None => Ok(default),
        }
    }

    pub(crate) fn optional_string_list(&self, key: &str) -> Result<Option<Vec<String>>, RpcError> {
        match self.get(key) {
            None => Ok(None),
            Some(Value::Array(items)) => items
                .iter()
                .map(|item| {
                    item.as_str().map(str::to_string).ok_or_else(|| {
                        RpcError::invalid_params(format!(
                            "params.{key} must be an array of strings"
                        ))
                    })
                })
                .collect::<Result<Vec<_>, _>>()
                .map(Some),
            Some(_) => Err(RpcError::invalid_params(format!(
                "params.{key} must be an array of strings"
            ))),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_valid_request_and_defaults_params() {
        let request =
            parse_request_text(r#"{"jsonrpc":"2.0","id":7,"method":"session.info"}"#).unwrap();
        assert_eq!(request.id, Value::from(7));
        assert_eq!(request.method, "session.info");
        assert!(request.params.is_null());
        assert_eq!(request.protocol_version, None);
    }

    #[test]
    fn rejects_malformed_envelopes() {
        let parse = parse_request_text("{").unwrap_err();
        assert_eq!(parse.error.unwrap().code, codes::PARSE_ERROR);
        let batch = parse_request_text("[]").unwrap_err();
        assert_eq!(batch.error.unwrap().code, codes::INVALID_REQUEST);
        let no_id = parse_request_text(r#"{"jsonrpc":"2.0","method":"x"}"#).unwrap_err();
        assert_eq!(no_id.error.unwrap().code, codes::INVALID_REQUEST);
        let version =
            parse_request_text(r#"{"jsonrpc":"2.0","protocol_version":"2.0","id":1,"method":"x"}"#)
                .unwrap_err();
        assert_eq!(
            version.error.unwrap().code,
            codes::UNSUPPORTED_PROTOCOL_VERSION
        );
        assert_eq!(version.id, Value::from(1));
    }

    #[test]
    fn responses_carry_protocol_version() {
        let response = RpcResponse::success(Value::from("a"), serde_json::json!({"ok": true}));
        let value = response.to_value();
        assert_eq!(value["protocol_version"], PROTOCOL_VERSION);
        assert_eq!(value["jsonrpc"], JSONRPC_VERSION);
        assert!(value.get("error").is_none());
    }
}
