pub use ardia_webkit::autofill::*;
use std::collections::HashMap;
use std::sync::Mutex;

use ardia_engine::{AutofillPrompt, AutofillPromptAction};
use ardia_state::TabId;
use serde_json::{Map, Value, json};
use zeroize::Zeroizing;

use super::dropdown::Row;
use super::services::{self, PageMessage, js_string};
use crate::coordinator::AppCoordinator;

#[derive(Clone, Debug)]
struct Target {
    tab: TabId,
    frame: String,
    #[cfg(target_os = "macos")]
    origin: String,
    token: String,
    kind: Kind,
    kind_type: String,
    typed: String,
    #[cfg(target_os = "macos")]
    needs_number: bool,
}

#[derive(Clone, Debug)]
enum Save {
    Card {
        fields: Value,
        number: Zeroizing<String>,
    },
    Address(Value),
}

#[derive(Clone, Debug)]
struct Offer {
    id: i64,
    kind: String,
    payload: Value,
    strike_key: String,
    save: Save,
}

#[derive(Default)]
struct Offers {
    queue: Vec<Offer>,
    shown: Option<Offer>,
}

#[derive(Default)]
struct Book {
    target: Option<Target>,
    entries: Vec<Value>,
    entries_token: String,
    ticket: u64,
    offers: HashMap<TabId, Offers>,
    strikes: HashMap<String, u32>,
    last_prompt: i64,
}

static BOOK: Mutex<Option<Book>> = Mutex::new(None);

fn with_book<R>(run: impl FnOnce(&mut Book) -> R) -> R {
    let mut slot = BOOK.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    run(slot.get_or_insert_with(|| Book {
        last_prompt: FIRST_PROMPT_ID,
        ..Book::default()
    }))
}

impl AppCoordinator {
    fn webkit_toggles(&self, tab: &TabId) -> Option<ardia_ui::ProfileFlags> {
        let state = self.store().snapshot();
        let listed = state.tab(tab.as_str())?;
        self.engine_profile_flags(&listed.profile_id)
    }

    fn webkit_frame_secure(&self, tab: &TabId, key: &str) -> bool {
        #[cfg(target_os = "macos")]
        {
            services::frame_is_secure(tab, key)
                && services::page_url(tab).is_some_and(|u| u.starts_with("https:"))
                && services::page_secure(tab)
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = (tab, key);
            false
        }
    }

    pub(crate) fn webkit_autofill_message(&self, tab: &TabId, message: &PageMessage) {
        let data = &message.data;
        let Some(token) = data
            .get("token")
            .and_then(Value::as_str)
            .filter(|t| !t.is_empty())
        else {
            return;
        };
        let page = self.webkit_page_origin(tab);
        let Some(origin) = message.origin.clone().filter(|o| Some(o) == page.as_ref()) else {
            let same = with_book(|book| book.target.as_ref().is_some_and(|t| t.token == token));
            if same {
                self.webkit_close_autofill(tab);
            }
            return;
        };
        match message.kind.as_str() {
            "field" => match data.get("event").and_then(Value::as_str).unwrap_or("show") {
                "show" | "input" => self.webkit_autofill_show(tab, token, &origin, data),
                "key" => {
                    let same =
                        with_book(|book| book.target.as_ref().is_some_and(|t| t.token == token));
                    if same {
                        self.webkit_autofill_key(
                            tab,
                            data.get("key").and_then(Value::as_str).unwrap_or_default(),
                        );
                    }
                }
                _ => {
                    let same =
                        with_book(|book| book.target.as_ref().is_some_and(|t| t.token == token));
                    if same {
                        self.webkit_close_autofill(tab);
                    }
                }
            },
            "submit" => self.webkit_autofill_submitted(tab, token, &origin, data),
            _ => {}
        }
    }

    fn webkit_autofill_show(&self, tab: &TabId, token: &str, origin: &str, data: &Value) {
        let Some(toggles) = self.webkit_toggles(tab) else {
            return self.webkit_close_autofill(tab);
        };
        let Some(kind) = data
            .get("kind")
            .and_then(Value::as_str)
            .and_then(Kind::parse)
        else {
            return self.webkit_close_autofill(tab);
        };
        let fills = match kind {
            Kind::Address => toggles.addresses_autofilled,
            Kind::Card => toggles.cards_autofilled,
        };
        let Some(kind_type) = data.get("type").and_then(Value::as_str).filter(|_| fills) else {
            return self.webkit_close_autofill(tab);
        };
        let rect = (
            data.get("x").and_then(Value::as_f64).unwrap_or(0.0),
            data.get("y").and_then(Value::as_f64).unwrap_or(0.0),
            data.get("width").and_then(Value::as_f64).unwrap_or(0.0),
            data.get("height").and_then(Value::as_f64).unwrap_or(0.0),
        );
        let frame = format!("autofill:{token}");
        let target = Target {
            tab: tab.clone(),
            frame: frame.clone(),
            #[cfg(target_os = "macos")]
            origin: origin.to_owned(),
            token: token.to_owned(),
            kind,
            kind_type: kind_type.to_owned(),
            typed: data
                .get("value")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .chars()
                .take(100)
                .collect(),
            #[cfg(target_os = "macos")]
            needs_number: data.get("needsNumber").and_then(Value::as_bool) == Some(true),
        };
        let input = data.get("event").and_then(Value::as_str) == Some("input");
        let (reuse, ticket) = with_book(|book| {
            let reuse = input
                && book
                    .target
                    .as_ref()
                    .is_some_and(|t| t.token == token && t.kind == kind)
                && book.entries_token == token;
            book.target = Some(target.clone());
            book.ticket += 1;
            (reuse, book.ticket)
        });
        if kind == Kind::Card && !self.webkit_frame_secure(tab, &frame) {
            let mut notice = Row::new("", INSECURE_NOTICE, "", "lock.slash");
            notice.enabled = false;
            return self.webkit_autofill_present(tab, vec![notice], rect);
        }
        if reuse {
            let rows = with_book(|book| {
                rows_for(
                    &book.entries,
                    kind,
                    &target.kind_type,
                    &target.typed,
                    &country,
                )
            });
            return self.webkit_autofill_present(tab, rows, rect);
        }
        let service = match kind {
            Kind::Address => "ac_autofill_addresses",
            Kind::Card => "ac_autofill_cards",
        };
        let list_key = match kind {
            Kind::Address => "addresses",
            Kind::Card => "cards",
        };
        let tab = tab.clone();
        let origin = origin.to_owned();
        self.webkit_call(&tab.clone(), service, json!({}), move |c, reply| {
            let list = reply
                .get(list_key)
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            let current = with_book(|book| {
                if book.ticket != ticket || book.target.as_ref().is_none_or(|t| t.tab != tab) {
                    return None;
                }
                book.entries = list;
                book.entries_token = target.token.clone();
                Some(rows_for(
                    &book.entries,
                    kind,
                    &target.kind_type,
                    &target.typed,
                    &country,
                ))
            });
            if c.webkit_page_origin(&tab).as_deref() != Some(origin.as_str()) {
                return;
            }
            if let Some(rows) = current {
                c.webkit_autofill_present(&tab, rows, rect);
            }
        });
    }

    fn webkit_autofill_present(&self, tab: &TabId, rows: Vec<Row>, rect: (f64, f64, f64, f64)) {
        if rows.is_empty() {
            return self.webkit_close_autofill(tab);
        }
        #[cfg(target_os = "macos")]
        {
            let Some((web, field)) = services::web_rect(tab, rect.0, rect.1, rect.2, rect.3) else {
                return self.webkit_close_autofill(tab);
            };
            let me = self.weak();
            let pick_tab = tab.clone();
            let on_pick = std::rc::Rc::new(move |row: Row| {
                if let Some(c) = me.upgrade() {
                    c.webkit_autofill_picked(&pick_tab, row);
                }
            });
            let sync_tab = tab.clone();
            let on_select = std::rc::Rc::new(move || sync_autofill_page(&sync_tab));
            let dismiss_tab = tab.clone();
            let on_dismiss = std::rc::Rc::new(move || {
                sync_autofill_page(&dismiss_tab);
                with_book(|book| book.target = None);
            });
            let shown = super::dropdown::show(
                rows,
                field,
                &web,
                super::dropdown::Handlers {
                    on_pick,
                    on_select,
                    on_dismiss,
                },
            );
            if !shown {
                return self.webkit_close_autofill(tab);
            }
            sync_autofill_page(tab);
        }
        #[cfg(not(target_os = "macos"))]
        let _ = (rows, rect);
    }

    fn webkit_autofill_key(&self, tab: &TabId, key: &str) {
        #[cfg(target_os = "macos")]
        {
            if !super::dropdown::is_shown() {
                return;
            }
            match key {
                "down" => super::dropdown::move_selection(1),
                "up" => super::dropdown::move_selection(-1),
                "enter" => match super::dropdown::selected_row() {
                    Some(row) => self.webkit_autofill_picked(tab, row),
                    None => self.webkit_close_autofill(tab),
                },
                _ => self.webkit_close_autofill(tab),
            }
        }
        #[cfg(not(target_os = "macos"))]
        let _ = (tab, key);
    }

    pub(crate) fn webkit_close_autofill(&self, tab: &TabId) {
        let target = with_book(|book| {
            if book.target.as_ref().is_some_and(|t| &t.tab == tab) {
                book.ticket += 1;
                book.target.take()
            } else {
                None
            }
        });
        let Some(target) = target else {
            return;
        };
        #[cfg(target_os = "macos")]
        super::dropdown::close();
        sync_target(&target, false, false);
    }

    #[cfg(target_os = "macos")]
    fn webkit_autofill_picked(&self, tab: &TabId, row: Row) {
        if !row.enabled {
            return;
        }
        let Some(target) = with_book(|book| book.target.clone()).filter(|t| &t.tab == tab) else {
            return;
        };
        if row.id == MANAGE_ROW {
            self.webkit_close_autofill(tab);
            let state = self.store().snapshot();
            if let Some(listed) = state.tab(tab.as_str()) {
                let destination = match target.kind {
                    Kind::Address => ardia_ui::settings::SettingsDestination::addresses(
                        listed.profile_id.clone(),
                    ),
                    Kind::Card => {
                        ardia_ui::settings::SettingsDestination::cards(listed.profile_id.clone())
                    }
                };
                self.effect(crate::coordinator::ShellEffect::OpenSettings(Some(
                    destination,
                )));
            }
            return;
        }
        let Some(entry) = with_book(|book| {
            book.entries
                .iter()
                .find(|e| e.get("id").and_then(Value::as_str) == Some(row.id.as_str()))
                .cloned()
        }) else {
            return;
        };
        self.webkit_close_autofill(tab);
        match target.kind {
            Kind::Address => {
                let mut values = Map::new();
                for key in ADDRESS_KEYS {
                    values.insert(key.into(), Value::String(text(&entry, key)));
                }
                values.insert(
                    "countryName".into(),
                    Value::String(country(&text(&entry, "country"))),
                );
                self.webkit_autofill_fill(
                    &target,
                    "address",
                    Value::Object(values),
                    "autofillAddressFill",
                );
            }
            Kind::Card => {
                let values = json!({
                    "name": text(&entry, "name"),
                    "network": text(&entry, "network"),
                    "expMonth": entry.get("expMonth").cloned().unwrap_or(Value::Null),
                    "expYear": entry.get("expYear").cloned().unwrap_or(Value::Null),
                });
                if !target.needs_number {
                    return self.webkit_autofill_fill(&target, "card", values, "autofillCardFill");
                }
                let args = Zeroizing::new(json!({ "id": row.id }).to_string());
                self.webkit_secret_call(
                    &target.tab.clone(),
                    "ac_autofill_card_number",
                    args,
                    move |c, reply| {
                        let Some(number) = reply
                            .get("number")
                            .and_then(Value::as_str)
                            .filter(|n| !n.is_empty())
                        else {
                            return c.webkit_service_count("autofillCardReauthRefused");
                        };
                        let mut values = values;
                        values["number"] = Value::String(number.to_owned());
                        c.webkit_autofill_fill(&target, "card", values, "autofillCardFill");
                    },
                );
            }
        }
    }

    #[cfg(target_os = "macos")]
    fn webkit_autofill_fill(
        &self,
        target: &Target,
        kind: &str,
        values: Value,
        counted: &'static str,
    ) {
        if self.webkit_page_origin(&target.tab).as_deref() != Some(target.origin.as_str()) {
            return;
        }
        let code = Zeroizing::new(format!(
            "window.__ardiaAutofill ? window.__ardiaAutofill.fill({}, {}, {}) : 0",
            js_string(&target.token),
            js_string(kind),
            values
        ));
        let me = self.weak();
        services::run(
            &target.tab,
            Some(&target.frame),
            &code,
            Some(Box::new(move |result| {
                if result.as_ref().and_then(Value::as_f64).unwrap_or(0.0) > 0.0
                    && let Some(c) = me.upgrade()
                {
                    c.webkit_service_count(counted);
                }
            })),
        );
    }

    fn webkit_autofill_submitted(&self, tab: &TabId, token: &str, origin: &str, data: &Value) {
        let state = self.store().snapshot();
        if state.tab(tab.as_str()).is_none_or(|t| t.is_incognito()) {
            return;
        }
        let Some(toggles) = self.webkit_toggles(tab) else {
            return;
        };
        let address = toggles
            .addresses_autofilled
            .then(|| data.get("address"))
            .flatten()
            .and_then(|raw| importable_address(raw, &region));
        let secure = self.webkit_frame_secure(tab, &format!("autofill:{token}"));
        let (year, month) = now_year_month();
        let card = toggles
            .cards_autofilled
            .then_some(())
            .filter(|_| secure)
            .and_then(|_| data.get("card"))
            .and_then(|card| importable_card(card, year, month));
        match card {
            Some(card) => self.webkit_offer_card(tab, origin, card, address),
            None => {
                if let Some(address) = address {
                    self.webkit_offer_address(tab, origin, address);
                }
            }
        }
    }

    fn webkit_offer_card(
        &self,
        tab: &TabId,
        origin: &str,
        card: (String, String, i64, i64),
        address: Option<Map<String, Value>>,
    ) {
        let (number, name, month, year) = card;
        let network = network_of(&number);
        let last4: String = number
            .chars()
            .skip(number.chars().count().saturating_sub(4))
            .collect();
        let strike_key = format!("card|{network}|{last4}");
        if with_book(|book| book.strikes.get(&strike_key).copied().unwrap_or(0)) >= MAX_STRIKES {
            if let Some(address) = address {
                self.webkit_offer_address(tab, origin, address);
            }
            return;
        }
        let tab = tab.clone();
        let origin = origin.to_owned();
        let number = Zeroizing::new(number);
        self.webkit_call(
            &tab.clone(),
            "ac_autofill_cards",
            json!({}),
            move |c, reply| {
                let saved = reply
                    .get("cards")
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default();
                if saved
                    .iter()
                    .any(|s| text(s, "last4") == last4 && text(s, "network") == network)
                {
                    if let Some(address) = address {
                        c.webkit_offer_address(&tab, &origin, address);
                    }
                    return;
                }
                let identifier = format!(
                    "{} • {}",
                    card_label(network, &last4),
                    expiry_label(month, year)
                );
                let payload = json!({
                    "kind": "saveCard",
                    "title": "Save card?",
                    "message": "To pay faster next time, save your card to your device",
                    "accept": "Save",
                    "decline": "No Thanks",
                    "footer": "",
                    "lines": [identifier],
                });
                let fields = json!({ "name": name, "expMonth": month, "expYear": year });
                c.webkit_enqueue_offer(
                    &tab,
                    "card",
                    payload,
                    &origin,
                    strike_key,
                    Save::Card { fields, number },
                );
            },
        );
    }

    fn webkit_offer_address(&self, tab: &TabId, origin: &str, address: Map<String, Value>) {
        let strike_key = format!("address|{origin}");
        if with_book(|book| book.strikes.get(&strike_key).copied().unwrap_or(0)) >= MAX_STRIKES {
            return;
        }
        let tab = tab.clone();
        let origin = origin.to_owned();
        self.webkit_call(
            &tab.clone(),
            "ac_autofill_addresses",
            json!({}),
            move |c, reply| {
                let saved = reply
                    .get("addresses")
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default();
                if let Some((kind, payload, fields)) = address_offer(&saved, &address) {
                    c.webkit_enqueue_offer(
                        &tab,
                        kind,
                        payload,
                        &origin,
                        strike_key,
                        Save::Address(fields),
                    );
                }
            },
        );
    }

    fn webkit_enqueue_offer(
        &self,
        tab: &TabId,
        kind: &str,
        payload: Value,
        origin: &str,
        strike_key: String,
        save: Save,
    ) {
        let closed = with_book(|book| {
            book.last_prompt += 1;
            let id = book.last_prompt;
            let mut full = payload;
            full["id"] = json!(id);
            full["origin"] = json!(origin);
            let offers = book.offers.entry(tab.clone()).or_default();
            offers.queue.retain(|o| o.kind != kind);
            let closed = offers
                .shown
                .take_if(|shown| shown.kind == kind)
                .map(|shown| shown.id);
            offers.queue.push(Offer {
                id,
                kind: kind.to_owned(),
                payload: full,
                strike_key,
                save,
            });
            closed
        });
        if let Some(id) = closed {
            self.webkit_close_autofill_prompt(tab, id);
        }
        self.webkit_show_next_offer(tab);
    }

    fn webkit_close_autofill_prompt(&self, tab: &TabId, id: i64) {
        if self.bridge.lock().prompts.clear_autofill(tab, Some(id)) {
            self.publish_prompts(tab);
        }
    }

    fn webkit_show_next_offer(&self, tab: &TabId) {
        let next = with_book(|book| {
            let offers = book.offers.get_mut(tab)?;
            if offers.shown.is_some() || offers.queue.is_empty() {
                return None;
            }
            let offer = offers.queue.remove(0);
            offers.shown = Some(offer.clone());
            Some(offer)
        });
        let Some(offer) = next else {
            return;
        };
        self.webkit_service_count(if offer.kind == "card" {
            "autofillCardSaveOffer"
        } else {
            "autofillAddressSaveOffer"
        });
        let Ok(prompt) = serde_json::from_value::<AutofillPrompt>(offer.payload) else {
            return;
        };
        if self.bridge.lock().prompts.autofill(tab, &prompt) {
            self.publish_prompts(tab);
        }
    }

    pub(crate) fn webkit_resolve_autofill(
        &self,
        tab: &TabId,
        prompt_id: i64,
        action: AutofillPromptAction,
    ) -> bool {
        if !crate::webkit::page::has(tab) {
            return false;
        }
        let offer = with_book(|book| {
            let offers = book.offers.get_mut(tab)?;
            offers.shown.take_if(|shown| shown.id == prompt_id)
        });
        let Some(offer) = offer else {
            return true;
        };
        match action {
            AutofillPromptAction::Accept => {
                with_book(|book| book.strikes.remove(&offer.strike_key));
                let counted = if offer.kind == "card" {
                    "autofillCardSave"
                } else {
                    "autofillAddressSave"
                };
                match offer.save {
                    Save::Card { fields, number } => {
                        let args = Zeroizing::new(
                            json!({ "card": fields, "number": number.as_str() }).to_string(),
                        );
                        self.webkit_secret_call(
                            tab,
                            "ac_autofill_save_card",
                            args,
                            move |c, reply| {
                                if reply.get("error").is_none() {
                                    c.webkit_service_count(counted);
                                }
                            },
                        );
                    }
                    Save::Address(fields) => {
                        let fields: Map<String, Value> = fields
                            .as_object()
                            .map(|o| {
                                o.iter()
                                    .filter_map(|(k, v)| match v {
                                        Value::String(s) => {
                                            Some((k.clone(), Value::String(s.clone())))
                                        }
                                        Value::Number(n) => {
                                            Some((k.clone(), Value::String(n.to_string())))
                                        }
                                        _ => None,
                                    })
                                    .collect()
                            })
                            .unwrap_or_default();
                        self.webkit_call(
                            tab,
                            "ac_autofill_save_address",
                            json!({ "address": fields }),
                            move |c, reply| {
                                if reply.get("error").is_none() {
                                    c.webkit_service_count(counted);
                                }
                            },
                        );
                    }
                }
            }
            AutofillPromptAction::Decline => {
                with_book(|book| *book.strikes.entry(offer.strike_key.clone()).or_default() += 1)
            }
            AutofillPromptAction::Dismiss => {}
        }
        self.webkit_close_autofill_prompt(tab, prompt_id);
        self.webkit_show_next_offer(tab);
        true
    }
}

fn sync_target(target: &Target, open: bool, picking: bool) {
    let code = format!(
        "window.__ardiaAutofill && window.__ardiaAutofill.dropdown({}, {open}, {picking})",
        js_string(&target.token)
    );
    services::run(&target.tab, Some(&target.frame), &code, None);
}

#[cfg(target_os = "macos")]
fn sync_autofill_page(tab: &TabId) {
    let Some(target) = with_book(|book| book.target.clone()).filter(|t| &t.tab == tab) else {
        return;
    };
    sync_target(
        &target,
        super::dropdown::is_shown(),
        super::dropdown::selected_row().is_some(),
    );
}
