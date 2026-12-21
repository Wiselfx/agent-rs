use super::{NativeModel, Provider};
use crate::{Json, Result, error::value_error, models::registry};
use serde_json::Value;

impl NativeModel {
    pub(super) fn calculate_cost(&self, response: &Json) -> Result<f64> {
        let tracking = self
            .config
            .get("cost_tracking")
            .and_then(Value::as_str)
            .unwrap_or("default");
        let cost = if self.provider == Provider::OpenRouter {
            response
                .pointer("/usage/cost")
                .and_then(Value::as_f64)
                .unwrap_or(0.0)
        } else if self.provider == Provider::Requesty {
            let cost = response
                .pointer("/usage/cost")
                .and_then(Value::as_f64)
                .unwrap_or(0.0);
            if cost == 0.0 {
                return Err(value_error(format!(
                    "No cost information available from Requesty API for model {}. Cost tracking is required but not provided by the API response.",
                    self.model_name()
                )));
            }
            cost
        } else {
            let usage = registry::usage(response);
            let mut prompt = usage
                .get("prompt_tokens")
                .and_then(Value::as_i64)
                .unwrap_or(0);
            let completion = usage
                .get("completion_tokens")
                .and_then(Value::as_i64)
                .unwrap_or(0);
            if self.provider == Provider::Portkey {
                let total = response
                    .pointer("/usage/total_tokens")
                    .and_then(Value::as_i64)
                    .unwrap_or(prompt + completion);
                if total - prompt - completion != 0 {
                    prompt = total - completion;
                }
            }
            let cached = usage
                .get("cached_tokens")
                .and_then(Value::as_i64)
                .unwrap_or(0);
            let written = usage
                .get("cache_write_tokens")
                .and_then(Value::as_i64)
                .unwrap_or(0);
            let mut cost = None;
            if let Some(prices) = self.config.get("pricing").and_then(Value::as_object) {
                let get = |key: &str| prices.get(key).and_then(Value::as_f64).unwrap_or(0.0) / 1e6;
                cost = Some(
                    (prompt - cached) as f64 * get("input")
                        + cached as f64 * get("cache_read")
                        + completion as f64 * get("output")
                        + written as f64 * get("cache_write"),
                );
            } else if prompt > 0 {
                if let Some(info) = self.cost_info() {
                    if let (Some(input), Some(output)) = (
                        info.get("input_cost_per_token").and_then(Value::as_f64),
                        info.get("output_cost_per_token").and_then(Value::as_f64),
                    ) {
                        cost = Some(
                            (prompt - cached) as f64 * input
                                + cached as f64
                                    * info
                                        .get("cache_read_input_token_cost")
                                        .and_then(Value::as_f64)
                                        .unwrap_or(0.0)
                                + completion as f64 * output
                                + written as f64
                                    * info
                                        .get("cache_creation_input_token_cost")
                                        .and_then(Value::as_f64)
                                        .unwrap_or(0.0),
                        );
                    }
                }
            }
            cost.unwrap_or(0.0)
        };
        if cost <= 0.0 && !(self.provider == Provider::OpenRouter && tracking == "ignore_errors") {
            if tracking == "ignore_errors" {
                return Ok(0.0);
            }
            return Err(value_error(format!(
                "Error calculating cost for model {}: Cost must be > 0.0, got {cost}. Perhaps it's not registered? Set cost_tracking: 'ignore_errors' or MSWEA_COST_TRACKING='ignore_errors'.",
                self.model_name()
            )));
        }
        Ok(cost)
    }
}
