use crate::mods;
use serde::{Deserialize, Serialize};
use std::time::Instant;

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RpcInvokePayload {
    pub namespace: String,
    pub method: String,
    pub params: Option<serde_json::Value>,
}

#[derive(Debug, Serialize)]
pub struct RpcError {
    pub code: String,
    pub message: String,
    pub details: Option<serde_json::Value>,
}

#[derive(Debug, Serialize)]
pub struct RpcEnvelope {
    pub ok: bool,
    pub data: Option<serde_json::Value>,
    pub error: Option<RpcError>,
}

impl RpcEnvelope {
    pub fn success(data: serde_json::Value) -> Self {
        Self {
            ok: true,
            data: Some(data),
            error: None,
        }
    }

    pub fn fail(error: crate::error::AppError) -> Self {
        Self {
            ok: false,
            data: None,
            error: Some(RpcError {
                code: error.code().to_string(),
                message: error.to_string(),
                details: error.details(),
            }),
        }
    }
}

#[tauri::command]
pub async fn rpc_invoke(payload: RpcInvokePayload, app_handle: tauri::AppHandle) -> RpcEnvelope {
    let start = Instant::now();
    let namespace = payload.namespace.clone();
    let method = payload.method.clone();

    let result = match payload.namespace.as_str() {
        "controllers" => mods::controllers::handle_rpc(&payload.method, payload.params, app_handle).await,
        "account" => {
            mods::account::rpc::handle_rpc(payload.method.as_str(), payload.params, app_handle)
                .await
        }
        "app" => {
            mods::app_state::rpc::handle_rpc(payload.method.as_str(), payload.params, app_handle)
                .await
        }
        "hosts" => {
            mods::hosts::rpc::handle_rpc(payload.method.as_str(), payload.params, app_handle).await
        }
        "session" => {
            mods::session::rpc::handle_rpc(payload.method.as_str(), payload.params, app_handle)
                .await
        }
        "settings" => {
            mods::settings::rpc::handle_rpc(payload.method.as_str(), payload.params, app_handle)
                .await
        }
        _ => Err(crate::error::AppError::Internal(format!(
            "Unknown namespace: {}",
            payload.namespace
        ))),
    };

    let duration_ms = start.elapsed().as_millis();
    super::runtime_logs::record(
        "rpc.result",
        "rpc",
        serde_json::json!({
            "namespace":namespace, "method":method,
            "result":result.as_ref().map(|_| "ok").unwrap_or_else(|error| error.code()),
            "fault":result.as_ref().err().map(super::runtime_logs::failure_summary),
            "durationMs":duration_ms as u64,
        }),
    );
    super::diagnostics::record(
        format!("{namespace}.{method}"),
        result
            .as_ref()
            .map(|_| "ok")
            .unwrap_or_else(|error| error.code())
            .into(),
        duration_ms as u64,
    );
    match result {
        Ok(data) => RpcEnvelope::success(data),
        Err(error) => {
            log::error!(
                "[RPC][OUT] {}.{} err code={} duration={}ms",
                namespace,
                method,
                error.code(),
                duration_ms
            );
            RpcEnvelope::fail(error)
        }
    }
}
