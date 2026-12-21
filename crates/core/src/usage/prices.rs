//! What a model's tokens would cost at its vendor's published API rate.
//!
//! This is an estimate for comparison, not a bill: most people run these agents on a
//! subscription, which is not charged per token at all. Rates are US dollars per million tokens
//! at the vendors' standard tier.
//!
//! They come from a maintained public price list (see [`super::price_feed`]), downloaded at most
//! once a day and kept beside the database, so a model released after this version of Yardsort
//! is priced as soon as the list has it. The table here is the fallback: what this release knew,
//! used for any model the list lacks and whenever there is no list at all (offline from the
//! start, or the download switched off). A model in neither has its tokens counted and its cost
//! left unknown, never guessed.
//!
//! Built in, as published on [`BUILT_IN_AS_OF`]:
//! - Anthropic: input and output per model; cache reads per model (they differ); cache writes at
//!   1.25× input for the five-minute cache and 2× for the hour-long one.
//! - OpenAI: input, cached input and output. Reasoning tokens are part of output.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

/// The day the built-in table was last checked against the vendors' prices.
pub const BUILT_IN_AS_OF: &str = "2026-12-21";

/// Dollars per million tokens.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Price {
    pub input: f64,
    pub cache_read: f64,
    pub output: f64,
    /// Writing to the five-minute cache, where the vendor charges for it separately.
    pub cache_write_5m: f64,
    /// Writing to the hour-long cache.
    pub cache_write_1h: f64,
}

const fn anthropic(input: f64, cache_read: f64, output: f64) -> Price {
    Price {
        input,
        cache_read,
        output,
        cache_write_5m: input * 1.25,
        cache_write_1h: input * 2.0,
    }
}

/// OpenAI (and xAI) charge nothing extra to write the cache: those tokens are ordinary input.
const fn openai(input: f64, cache_read: f64, output: f64) -> Price {
    Price {
        input,
        cache_read,
        output,
        cache_write_5m: input,
        cache_write_1h: input,
    }
}

const BUILT_IN: &[(&str, Price)] = &[
    ("claude-fable-5-2", anthropic(8.0, 0.20, 40.0)),
    ("claude-fable-5-1", anthropic(10.0, 0.25, 50.0)),
    ("claude-mythos-5-1", anthropic(10.0, 0.25, 50.0)),
    ("claude-fable-5", anthropic(10.0, 1.0, 50.0)),
    ("claude-mythos-5", anthropic(10.0, 1.0, 50.0)),
    ("claude-opus-5-5", anthropic(4.0, 0.20, 20.0)),
    ("claude-opus-5", anthropic(5.0, 0.50, 25.0)),
    ("claude-opus-4-8", anthropic(5.0, 0.50, 25.0)),
    ("claude-opus-4-7", anthropic(5.0, 0.50, 25.0)),
    ("claude-opus-4-6", anthropic(5.0, 0.50, 25.0)),
    ("claude-sonnet-5-5", anthropic(2.0, 0.10, 10.0)),
    ("claude-sonnet-5", anthropic(2.0, 0.20, 10.0)),
    ("claude-sonnet-4-6", anthropic(3.0, 0.30, 15.0)),
    ("claude-haiku-5-5", anthropic(0.10, 0.01, 0.50)),
    ("claude-haiku-4-5", anthropic(1.0, 0.10, 5.0)),
    ("gpt-6.3-astra", openai(8.0, 0.40, 40.0)),
    ("gpt-6.2-astra", openai(8.0, 0.40, 40.0)),
    ("gpt-6.2-sol", openai(2.0, 0.10, 10.0)),
    ("gpt-6.1-terra", openai(1.0, 0.05, 5.0)),
    ("gpt-6-astra", openai(10.0, 1.0, 50.0)),
    ("gpt-6.1-sol", openai(2.0, 0.10, 10.0)),
    ("gpt-6-sol", openai(2.0, 0.20, 10.0)),
    ("gpt-6-luna", openai(0.10, 0.01, 0.50)),
    ("gpt-5.6-sol", openai(5.0, 0.50, 30.0)),
    ("gpt-5.6-terra", openai(2.0, 0.20, 12.0)),
    ("gpt-5.6-luna", openai(0.20, 0.02, 1.20)),
    ("gpt-5.5", openai(5.0, 0.50, 30.0)),
    ("gpt-5.4", openai(2.50, 0.25, 15.0)),
    ("gpt-5.4-mini", openai(0.75, 0.075, 4.50)),
    ("gpt-5.4-nano", openai(0.20, 0.02, 1.25)),
    ("gpt-5.3-codex", openai(1.75, 0.175, 14.0)),
    ("gpt-5.2", openai(1.75, 0.175, 14.0)),
    ("gpt-5.1", openai(1.25, 0.125, 10.0)),
    ("gpt-5", openai(1.25, 0.125, 10.0)),
    ("gpt-5-mini", openai(0.25, 0.025, 2.0)),
    ("gpt-5-nano", openai(0.05, 0.005, 0.40)),
];

/// Models that no price list carries, priced as the model their vendor runs the same job on.
/// Each is a known fact, not a resemblance; a name that merely looks like another is still
/// unknown.
///
/// - `codex-auto-review` is Codex's automatic approval reviewer when signed in with ChatGPT.
///   With an API key — the one way it is billed per token — and on Bedrock, Codex runs that same
///   review on `gpt-5.6-luna` (`API_KEY_APPROVAL_REVIEW_PREFERRED_MODEL` in Codex's
///   `model-provider/src/provider.rs`).
const ALIASES: &[(&str, &str)] = &[("codex-auto-review", "gpt-5.6-luna")];

/// Where a list's rates came from.
#[derive(Debug, Clone, PartialEq)]
pub enum Origin {
    /// Only the table built into this release.
    BuiltIn,
    /// A downloaded price list, last confirmed current at this time (epoch milliseconds).
    Downloaded { checked_at_ms: i64 },
}

/// The rates Usage prices with: a downloaded list over the built-in table.
#[derive(Debug, Clone, PartialEq)]
pub struct PriceList {
    downloaded: HashMap<String, Price>,
    origin: Origin,
}

impl PriceList {
    /// The built-in table alone.
    pub fn built_in() -> Self {
        Self {
            downloaded: HashMap::new(),
            origin: Origin::BuiltIn,
        }
    }

    /// A downloaded list, with the built-in table behind it for models the list lacks.
    pub fn downloaded(prices: HashMap<String, Price>, checked_at_ms: i64) -> Self {
        Self {
            downloaded: prices,
            origin: Origin::Downloaded { checked_at_ms },
        }
    }

    pub fn origin(&self) -> &Origin {
        &self.origin
    }

    pub(crate) fn entries(&self) -> &HashMap<String, Price> {
        &self.downloaded
    }

    /// The price of a model as an agent names it. Agents decorate the id — a provider in front
    /// (`anthropic/…`), a date behind (`…-20251001`), a context size in brackets (`…[1m]`) — so
    /// those are taken off; what is left must then match exactly, in the downloaded list, the
    /// built-in table, or as one of the known [`ALIASES`]. A near miss is not a match:
    /// `gpt-5.4-pro` costs ten times `gpt-5.4`.
    pub fn price(&self, model: &str) -> Option<Price> {
        let id = normalize(model);
        self.exact(&id).or_else(|| {
            ALIASES
                .iter()
                .find(|(alias, _)| *alias == id)
                .and_then(|(_, target)| self.exact(target))
        })
    }

    fn exact(&self, id: &str) -> Option<Price> {
        self.downloaded.get(id).copied().or_else(|| {
            BUILT_IN
                .iter()
                .find(|(known, _)| *known == id)
                .map(|(_, price)| *price)
        })
    }
}

/// The vendors whose models the agents Usage reads run on. A list's entries for anything else —
/// resellers, clouds, other vendors' copies of these models at their own rates — are left out.
const VENDORS: &[&str] = &["anthropic", "openai", "xai"];

/// The models in a LiteLLM `model_prices_and_context_window.json`, at their vendor's own rate.
///
/// An entry counts when it is a text model sold by one of [`VENDORS`] directly, named either
/// bare (`gpt-6.3-astra`) or under its vendor (`xai/grok-4.6`), with input and output rates.
/// Its key is then normalised the same way an agent's model id is, so matching stays exact.
/// LiteLLM gives rates per token; they are kept per million.
pub fn parse_litellm(body: &[u8]) -> Result<HashMap<String, Price>, String> {
    let all: HashMap<String, serde_json::Value> = serde_json::from_slice(body)
        .map_err(|error| format!("The price list is not the JSON expected: {error}"))?;
    let mut prices: HashMap<String, ((u8, &str), Price)> = HashMap::new();
    for (key, entry) in &all {
        let Some(vendor) = entry.get("litellm_provider").and_then(|v| v.as_str()) else {
            continue;
        };
        if !VENDORS.contains(&vendor) {
            continue;
        }
        let bare = match key.split_once('/') {
            None => true,
            Some((prefix, rest)) if prefix == vendor && !rest.contains('/') => false,
            Some(_) => continue,
        };
        let mode = entry.get("mode").and_then(|v| v.as_str());
        if !matches!(mode, None | Some("chat" | "responses" | "completion")) {
            continue;
        }
        let rate = |field: &str| {
            entry
                .get(field)
                .and_then(|v| v.as_f64())
                .filter(|v| v.is_finite() && *v >= 0.0)
                // Per million, without the float noise of the conversion.
                .map(|per_token| (per_token * 1e12).round() / 1e6)
        };
        let (Some(input), Some(output)) =
            (rate("input_cost_per_token"), rate("output_cost_per_token"))
        else {
            continue;
        };
        let cache_read = rate("cache_read_input_token_cost").unwrap_or(input);
        let price = if vendor == "anthropic" {
            Price {
                input,
                cache_read,
                output,
                cache_write_5m: rate("cache_creation_input_token_cost").unwrap_or(input * 1.25),
                cache_write_1h: rate("cache_creation_input_token_cost_above_1hr")
                    .unwrap_or(input * 2.0),
            }
        } else {
            // The list gives OpenAI a cache-write rate its vendor does not charge; their logs
            // never report such tokens anyway. Kept as input, like the built-in table.
            openai(input, cache_read, output)
        };
        let id = normalize(key);
        if id.is_empty() {
            continue;
        }
        // Several keys can name one model: `claude-x`, `claude-x-20250101`, `anthropic/claude-x`.
        // Should their rates differ, the choice must not depend on the order they are read in:
        // the plain name first, then a dated one, then one under its vendor; among equals the
        // greatest key, which for dated snapshots is the latest.
        let rank = (
            if key.as_str() == id {
                2
            } else if bare {
                1
            } else {
                0
            },
            key.as_str(),
        );
        if prices.get(&id).is_none_or(|(known, _)| rank > *known) {
            prices.insert(id, (rank, price));
        }
    }
    if prices.is_empty() {
        return Err("The price list has no Anthropic, OpenAI or xAI models in it.".to_owned());
    }
    Ok(prices
        .into_iter()
        .map(|(id, (_, price))| (id, price))
        .collect())
}

fn normalize(model: &str) -> String {
    let mut id = model.trim().to_ascii_lowercase();
    if let Some((_, rest)) = id.rsplit_once('/') {
        id = rest.to_owned();
    }
    if let Some(open) = id.find('[') {
        id.truncate(open);
    }
    // A trailing `-YYYYMMDD` snapshot date.
    if let Some((base, date)) = id.rsplit_once('-') {
        if date.len() == 8 && date.bytes().all(|b| b.is_ascii_digit()) {
            id = base.to_owned();
        }
    }
    id
}

#[cfg(test)]
mod tests {
    use super::*;

    fn price(model: &str) -> Option<Price> {
        PriceList::built_in().price(model)
    }

    #[test]
    fn decorated_ids_find_their_model() {
        assert_eq!(price("claude-opus-5-5"), price("anthropic/claude-opus-5-5"));
        assert_eq!(price("claude-haiku-4-5-20251001").unwrap().input, 1.0);
        assert_eq!(price("claude-opus-5-5[1m]").unwrap().output, 20.0);
        assert_eq!(price("GPT-6-Astra").unwrap().cache_read, 1.0);
    }

    #[test]
    fn a_near_miss_is_unknown_rather_than_priced_like_its_neighbour() {
        assert_eq!(price("gpt-5.4-pro"), None);
        assert_eq!(price("grok-4.7-build"), None);
        assert_eq!(price("claude-opus-5-5-fast"), None);
        assert_eq!(price("gpt-6.4-astra"), None);
        assert_eq!(price("codex-auto-review-2"), None);
        assert_eq!(price(""), None);
    }

    #[test]
    fn anthropic_cache_writes_cost_more_than_input_and_openai_ones_do_not() {
        let claude = price("claude-sonnet-5-5").unwrap();
        assert_eq!(claude.cache_write_5m, 2.5);
        assert_eq!(claude.cache_write_1h, 4.0);
        let gpt = price("gpt-6-sol").unwrap();
        assert_eq!(gpt.cache_write_5m, gpt.input);
    }

    #[test]
    fn codex_auto_review_is_priced_as_the_model_codex_bills_that_review_on() {
        let list = PriceList::built_in();
        assert_eq!(list.price("codex-auto-review"), list.price("gpt-5.6-luna"));
        // And it follows that model's rate when a downloaded list changes it.
        let luna = openai(0.3, 0.03, 1.5);
        let list = PriceList::downloaded(HashMap::from([("gpt-5.6-luna".to_owned(), luna)]), 0);
        assert_eq!(list.price("codex-auto-review"), Some(luna));
    }

    #[test]
    fn a_downloaded_rate_wins_and_the_built_in_table_covers_what_the_list_lacks() {
        let newer = openai(9.0, 0.9, 45.0);
        let list = PriceList::downloaded(HashMap::from([("gpt-6-astra".to_owned(), newer)]), 0);
        assert_eq!(list.price("gpt-6-astra"), Some(newer));
        assert_eq!(list.price("claude-opus-5-5").unwrap().input, 4.0);
        assert_eq!(list.price("gpt-5.4-pro"), None);
    }

    #[test]
    fn a_litellm_list_gives_each_vendors_own_text_models_per_million() {
        let body = br#"{
            "sample_spec": {"litellm_provider": "one of the providers", "input_cost_per_token": 0.0},
            "gpt-7-nova": {"litellm_provider": "openai", "mode": "chat",
                "input_cost_per_token": 3e-06, "output_cost_per_token": 1.5e-05,
                "cache_read_input_token_cost": 3e-07, "cache_creation_input_token_cost": 3.75e-06},
            "claude-opus-6": {"litellm_provider": "anthropic", "mode": "chat",
                "input_cost_per_token": 6e-06, "output_cost_per_token": 3e-05,
                "cache_read_input_token_cost": 6e-07,
                "cache_creation_input_token_cost": 7.5e-06,
                "cache_creation_input_token_cost_above_1hr": 1.2e-05},
            "claude-haiku-6": {"litellm_provider": "anthropic",
                "input_cost_per_token": 1e-06, "output_cost_per_token": 5e-06},
            "xai/grok-5": {"litellm_provider": "xai", "mode": "chat",
                "input_cost_per_token": 2e-06, "output_cost_per_token": 1e-05,
                "cache_read_input_token_cost": 5e-07},
            "openai/gpt-7-nova": {"litellm_provider": "openai", "mode": "chat",
                "input_cost_per_token": 1e-03, "output_cost_per_token": 1e-03},
            "azure/gpt-7-nova": {"litellm_provider": "azure", "mode": "chat",
                "input_cost_per_token": 9e-06, "output_cost_per_token": 9e-05},
            "bedrock/us/anthropic/claude-opus-6": {"litellm_provider": "anthropic",
                "input_cost_per_token": 9e-06, "output_cost_per_token": 9e-05},
            "gpt-image-3": {"litellm_provider": "openai", "mode": "image_generation",
                "input_cost_per_token": 5e-06, "output_cost_per_token": 4e-05},
            "gpt-7-free": {"litellm_provider": "openai", "mode": "chat",
                "input_cost_per_token": -1, "output_cost_per_token": 0.0}
        }"#;
        let prices = parse_litellm(body).unwrap();
        let mut ids: Vec<&str> = prices.keys().map(String::as_str).collect();
        ids.sort();
        assert_eq!(
            ids,
            ["claude-haiku-6", "claude-opus-6", "gpt-7-nova", "grok-5"]
        );

        let near = |a: f64, b: f64| (a - b).abs() < 1e-9;
        let gpt = prices["gpt-7-nova"];
        assert!(near(gpt.input, 3.0) && near(gpt.cache_read, 0.3) && near(gpt.output, 15.0));
        assert!(near(gpt.cache_write_5m, 3.0), "OpenAI writes are input");
        let opus = prices["claude-opus-6"];
        assert!(near(opus.cache_write_5m, 7.5) && near(opus.cache_write_1h, 12.0));
        let haiku = prices["claude-haiku-6"];
        assert!(near(haiku.cache_read, 1.0) && near(haiku.cache_write_1h, 2.0));
        assert!(near(prices["grok-5"].cache_read, 0.5));

        let list = PriceList::downloaded(prices, 0);
        assert!(near(list.price("xai/grok-5").unwrap().output, 10.0));
        assert_eq!(list.price("gpt-7-nova-pro"), None);
    }

    #[test]
    fn keys_naming_one_model_resolve_the_same_way_whatever_order_they_are_read_in() {
        let entry = |input: f64| {
            format!(
                r#"{{"litellm_provider": "anthropic", "mode": "chat",
                    "input_cost_per_token": {input}, "output_cost_per_token": 1e-05}}"#
            )
        };
        let list = |keys: &[(&str, f64)]| {
            let body = keys
                .iter()
                .map(|(key, input)| format!("{key:?}: {}", entry(*input)))
                .collect::<Vec<_>>()
                .join(",");
            parse_litellm(format!("{{{body}}}").as_bytes()).unwrap()
        };
        // The plain name wins over a dated or vendor-prefixed one, in either order.
        let plain = [
            ("anthropic/claude-x", 9e-06),
            ("claude-x-20250101", 8e-06),
            ("claude-x", 1e-06),
        ];
        let mut reversed = plain;
        reversed.reverse();
        assert_eq!(list(&plain)["claude-x"].input, 1.0);
        assert_eq!(list(&reversed)["claude-x"].input, 1.0);
        // With only snapshots, the latest.
        let dated = [("claude-y-20250101", 2e-06), ("claude-y-20251001", 3e-06)];
        let mut reversed = dated;
        reversed.reverse();
        assert_eq!(list(&dated)["claude-y"].input, 3.0);
        assert_eq!(list(&reversed)["claude-y"].input, 3.0);
    }

    #[test]
    fn a_list_that_is_not_one_is_refused() {
        assert!(parse_litellm(b"<html>rate limited</html>").is_err());
        assert!(parse_litellm(b"{}").is_err());
        assert!(parse_litellm(br#"{"x": {"litellm_provider": "azure"}}"#).is_err());
    }
}
