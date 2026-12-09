use std::{collections::HashMap, sync::LazyLock};

type Messages = HashMap<String, String>;

static EN: LazyLock<Messages> = LazyLock::new(|| {
    serde_json::from_str(include_str!("../../src/i18n/locales/en.json"))
        .expect("Invalid en desktop locale")
});
static ZH_CN: LazyLock<Messages> = LazyLock::new(|| {
    serde_json::from_str(include_str!("../../src/i18n/locales/zh-CN.json"))
        .expect("Invalid zh-CN desktop locale")
});

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Locale {
    #[default]
    En,
    ZhCn,
}

impl Locale {
    pub(crate) fn from_id(id: &str) -> Option<Self> {
        match id {
            "en" => Some(Self::En),
            "zh-CN" => Some(Self::ZhCn),
            _ => None,
        }
    }

    fn messages(self) -> &'static Messages {
        match self {
            Self::En => &EN,
            Self::ZhCn => &ZH_CN,
        }
    }

    pub(crate) fn text(self, key: &'static str) -> &'static str {
        self.messages().get(key).map_or(key, String::as_str)
    }

    pub(crate) fn format(self, key: &'static str, params: &[(&str, &str)]) -> String {
        interpolate(self.text(key), params)
    }
}

fn interpolate(mut template: &str, params: &[(&str, &str)]) -> String {
    let mut output = String::with_capacity(template.len());
    while let Some((prefix, placeholder)) = template.split_once("{{") {
        let Some((name, rest)) = placeholder.split_once("}}") else {
            break;
        };
        output.push_str(prefix);
        if let Some((_, value)) = params.iter().find(|(param, _)| *param == name) {
            output.push_str(value);
        } else {
            output.push_str("{{");
            output.push_str(name);
            output.push_str("}}");
        }
        template = rest;
    }
    output.push_str(template);
    output
}

#[cfg(test)]
mod tests;
