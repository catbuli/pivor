use crate::process::model_query::query_error;
use pivor_core::{ApiError, CliId, CliModel, CliModelCatalog};
use serde_json::Value;
use std::collections::HashMap;

const MAX_ROUTE_BYTES: usize = 256;
const ROUTE_FORMAT: &str = "Use provider/model format for a DeepSeek model route";

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ModelRoute {
    pub provider: String,
    pub model: String,
}

impl ModelRoute {
    pub(crate) fn parse(value: &str) -> Result<Self, ApiError> {
        let (provider, model) = value
            .split_once('/')
            .ok_or_else(|| ApiError::new("invalid_request", ROUTE_FORMAT))?;
        if value.len() > MAX_ROUTE_BYTES {
            return Err(invalid_route());
        }
        let provider = provider.replace("%2F", "/").replace("%25", "%");
        let route = Self::from_parts(&provider, model)?;
        if route.id() != value {
            return Err(invalid_route());
        }
        Ok(route)
    }

    pub(super) fn from_parts(provider: &str, model: &str) -> Result<Self, ApiError> {
        let encoded_provider_bytes = provider.len()
            + 2 * provider
                .bytes()
                .filter(|byte| matches!(byte, b'%' | b'/'))
                .count();
        if encoded_provider_bytes + 1 + model.len() > MAX_ROUTE_BYTES
            || [provider, model].into_iter().any(|part| {
                part.is_empty() || part.trim() != part || part.chars().any(char::is_control)
            })
        {
            return Err(invalid_route());
        }
        Ok(Self {
            provider: provider.to_owned(),
            model: model.to_owned(),
        })
    }

    pub(crate) fn from_acp(value: &str) -> Result<Self, ApiError> {
        let [provider, model]: [String; 2] = serde_json::from_str(value).map_err(|_| {
            ApiError::new(
                "invalid_request",
                "Expected a DeepSeek ACP selector [provider, model]",
            )
        })?;
        Self::from_parts(&provider, &model)
    }

    pub(crate) fn id(&self) -> String {
        let provider = self.provider.replace('%', "%25").replace('/', "%2F");
        format!("{provider}/{}", self.model)
    }

    #[cfg(test)]
    pub(crate) fn acp_value(&self) -> Result<String, ApiError> {
        serde_json::to_string(&[&self.provider, &self.model]).map_err(crate::internal)
    }
}

pub(super) struct AcpCatalog {
    pub catalog: CliModelCatalog,
    pub selectors: HashMap<String, String>,
}

pub(crate) fn unsupported_model() -> ApiError {
    ApiError::new(
        "unsupported_model_override",
        "The selected DeepSeek model route was not found in the Harness model catalog",
    )
}

pub(crate) fn resolve_model(
    catalog: &CliModelCatalog,
    model: Option<&str>,
    effort: Option<&str>,
) -> Result<String, ApiError> {
    let selected = model
        .or(catalog.default_model.as_deref())
        .and_then(|id| catalog.models.iter().find(|model| model.id == id))
        .ok_or_else(unsupported_model)?;
    if let Some(effort) = effort
        && (selected.reasoning_efforts_known != Some(true)
            || !selected
                .reasoning_efforts
                .iter()
                .any(|value| value == effort))
    {
        return Err(ApiError::new(
            "unsupported_reasoning_effort",
            "The selected DeepSeek model route does not advertise this reasoning effort. Refresh the model list and choose again",
        ));
    }
    Ok(selected.id.clone())
}

pub(super) fn parse_config_options(response: &Value) -> Result<AcpCatalog, ApiError> {
    let options = response["configOptions"]
        .as_array()
        .ok_or_else(|| query_error("Harness did not return ACP config options"))?;
    let model = options
        .iter()
        .find(|option| option["id"] == "model")
        .ok_or_else(|| query_error("Harness did not advertise an ACP model option"))?;
    let current = model["currentValue"]
        .as_str()
        .and_then(|value| ModelRoute::from_acp(value).ok())
        .ok_or_else(|| query_error("Harness did not return a valid current model route"))?
        .id();
    let groups = model["options"]
        .as_array()
        .ok_or_else(|| query_error("Harness did not return ACP model groups"))?;
    let mut models = Vec::new();
    let mut selectors = HashMap::new();
    for group in groups {
        let (Some(provider), Some(entries)) =
            (group["group"].as_str(), group["options"].as_array())
        else {
            continue;
        };
        for entry in entries {
            let Some((raw, route)) = entry["value"]
                .as_str()
                .and_then(|raw| ModelRoute::from_acp(raw).ok().map(|route| (raw, route)))
                .filter(|(_, route)| route.provider == provider)
            else {
                continue;
            };
            let id = route.id();
            let std::collections::hash_map::Entry::Vacant(selector) = selectors.entry(id.clone())
            else {
                continue;
            };
            selector.insert(raw.to_owned());
            let name = entry["name"]
                .as_str()
                .filter(|name| !name.trim().is_empty())
                .unwrap_or(&route.model);
            models.push(CliModel {
                reasoning_efforts_known: Some(id == current),
                id,
                name: format!("{name} · {provider}"),
                reasoning_efforts: Vec::new(),
                default_reasoning_effort: None,
            });
        }
    }
    let selected = models
        .iter_mut()
        .find(|model| model.id == current)
        .ok_or_else(|| query_error("The current Harness model is missing from its ACP group"))?;
    if let Some(reasoning) = options
        .iter()
        .find(|option| option["id"] == "reasoning_effort")
    {
        let efforts = reasoning["options"]
            .as_array()
            .ok_or_else(|| query_error("Harness did not return ACP reasoning effort choices"))?;
        for effort in efforts
            .iter()
            .filter_map(|entry| entry["value"].as_str())
            .filter(|value| !value.is_empty())
        {
            if !selected
                .reasoning_efforts
                .iter()
                .any(|value| value == effort)
            {
                selected.reasoning_efforts.push(effort.to_owned());
            }
        }
        selected.default_reasoning_effort = reasoning["currentValue"]
            .as_str()
            .filter(|value| !value.is_empty())
            .map(str::to_owned);
    }
    let reasoning_efforts = selected.reasoning_efforts.clone();
    Ok(AcpCatalog {
        catalog: CliModelCatalog {
            cli_id: CliId::Deepseek,
            models,
            default_model: Some(current),
            reasoning_efforts,
            model_override: true,
            reasoning_override: true,
            model_list_supported: true,
            detail: "Discovered model routes from Harness ACP".into(),
        },
        selectors,
    })
}

fn invalid_route() -> ApiError {
    ApiError::new(
        "invalid_request",
        "Use provider/model format with nonempty parts, no surrounding whitespace or control characters, and at most 256 bytes",
    )
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct EffectiveSelection<'a> {
    pub route: &'a ModelRoute,
    pub reasoning_effort: Option<&'a str>,
}

pub(crate) fn effective_selection<'a>(
    web_route: &'a ModelRoute,
    web_effort: Option<&'a str>,
    model_override: Option<&'a ModelRoute>,
    effort_override: Option<&'a str>,
) -> EffectiveSelection<'a> {
    let route = model_override.unwrap_or(web_route);
    let reasoning_effort = effort_override.or(web_effort.filter(|_| route == web_route));
    EffectiveSelection {
        route,
        reasoning_effort,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preserves_provider_identity_and_all_slashes_in_the_model() {
        let first = ModelRoute::parse("deepseek-official/owner/model/variant").unwrap();
        let second = ModelRoute::parse("deepseek-account/owner/model/variant").unwrap();
        assert_eq!(first.provider, "deepseek-official");
        assert_eq!(first.model, "owner/model/variant");
        assert_eq!(first.model, second.model);
        assert_ne!(first, second);
        assert_eq!(first.id(), "deepseek-official/owner/model/variant");
        assert_eq!(second.id(), "deepseek-account/owner/model/variant");
    }

    #[test]
    fn encodes_provider_once_and_leaves_the_model_untouched() {
        let route = ModelRoute::parse("private%2Fendpoint%252F%25/org/model%2F%25").unwrap();
        assert_eq!(route.provider, "private/endpoint%2F%");
        assert_eq!(route.model, "org/model%2F%25");
        assert_eq!(route.id(), "private%2Fendpoint%252F%25/org/model%2F%25");
        assert_eq!(ModelRoute::parse(&route.id()).unwrap(), route);
    }

    #[test]
    fn rejects_invalid_routes_and_limits_ids_by_utf8_bytes() {
        for id in [
            "",
            "/model",
            "provider/",
            " provider/model",
            "provider /model",
            "provider/ model",
            "provider/model\u{00a0}",
            "pro\0vider/model",
            "provider/mod\u{007f}el",
        ] {
            assert_eq!(
                ModelRoute::parse(id).unwrap_err().code,
                "invalid_request",
                "{id:?}"
            );
        }
        let bare = ModelRoute::parse("deepseek-flash").unwrap_err();
        assert_eq!(bare.code, "invalid_request");
        assert!(bare.message.contains("provider/model"));
        let at_limit = format!("p/{}/xy", "界".repeat(83));
        assert_eq!(at_limit.len(), 254);
        assert!(ModelRoute::parse(&format!("{at_limit}zz")).is_ok());
        assert!(ModelRoute::parse(&format!("{at_limit}zzz")).is_err());
    }

    #[test]
    fn acp_requires_a_pair_of_strings_and_round_trips_literal_values() {
        let selector = r#"["my/%2F-provider","org/model\"beta"]"#;
        let route = ModelRoute::from_acp(selector).unwrap();
        assert_eq!(route.provider, "my/%2F-provider");
        assert_eq!(route.model, "org/model\"beta");
        assert_eq!(route.acp_value().unwrap(), selector);
        assert_eq!(ModelRoute::parse(&route.id()).unwrap(), route);
        for selector in [
            "provider/model",
            "null",
            r#"{"provider":"p","model":"m"}"#,
            r#"["p"]"#,
            r#"["p","m","extra"]"#,
            r#"["p",7]"#,
            r#"[null,"m"]"#,
            r#"["","m"]"#,
            r#"["p",""]"#,
            r#"["p","\u0000"]"#,
        ] {
            assert_eq!(
                ModelRoute::from_acp(selector).unwrap_err().code,
                "invalid_request"
            );
        }
    }

    #[test]
    fn inherits_web_effort_only_for_the_identical_provider_and_model() {
        let web = ModelRoute::parse("first/same-name").unwrap();
        let same = ModelRoute::parse("first/same-name").unwrap();
        let providers_model = ModelRoute::parse("second/same-name").unwrap();
        let other_model = ModelRoute::parse("first/other").unwrap();
        for (model_override, effort_override, expected_effort) in [
            (None, None, Some("max")),
            (None, Some("low"), Some("low")),
            (Some(&same), None, Some("max")),
            (Some(&providers_model), None, None),
            (Some(&other_model), None, None),
            (Some(&providers_model), Some("high"), Some("high")),
        ] {
            assert_eq!(
                effective_selection(&web, Some("max"), model_override, effort_override),
                EffectiveSelection {
                    route: model_override.unwrap_or(&web),
                    reasoning_effort: expected_effort,
                }
            );
        }
    }
}
