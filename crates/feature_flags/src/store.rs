use std::any::TypeId;
use std::sync::Arc;

use collections::HashMap;
use fs::Fs;
use gpui::{App, BorrowAppContext, Subscription};
use settings::{Settings, SettingsStore, update_settings_file};

use crate::{FeatureFlag, FeatureFlagValue, FeatureFlagsSettings, ZED_DISABLE_STAFF};

pub struct FeatureFlagDescriptor {
    pub name: &'static str,
    pub variants: fn() -> Vec<FeatureFlagVariant>,
    pub on_variant_key: fn() -> &'static str,
    pub default_variant_key: fn() -> &'static str,
    pub enabled_for_all: fn() -> bool,
    pub enabled_for_staff: fn() -> bool,
    pub type_id: fn() -> TypeId,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FeatureFlagVariant {
    pub override_key: &'static str,
    pub label: &'static str,
}

inventory::collect!(FeatureFlagDescriptor);

#[doc(hidden)]
pub mod __private {
    pub use inventory;
}

/// Submits a [`FeatureFlagDescriptor`] for this flag so it shows up in the
/// configuration UI and in `FeatureFlagStore::known_flags()`.
#[macro_export]
macro_rules! register_feature_flag {
    ($flag:ty) => {
        $crate::__private::inventory::submit! {
            $crate::FeatureFlagDescriptor {
                name: <$flag as $crate::FeatureFlag>::NAME,
                variants: || {
                    <<$flag as $crate::FeatureFlag>::Value as $crate::FeatureFlagValue>::all_variants()
                        .iter()
                        .map(|v| $crate::FeatureFlagVariant {
                            override_key: <<$flag as $crate::FeatureFlag>::Value as $crate::FeatureFlagValue>::override_key(v),
                            label: <<$flag as $crate::FeatureFlag>::Value as $crate::FeatureFlagValue>::label(v),
                        })
                        .collect()
                },
                on_variant_key: || {
                    <<$flag as $crate::FeatureFlag>::Value as $crate::FeatureFlagValue>::override_key(
                        &<<$flag as $crate::FeatureFlag>::Value as $crate::FeatureFlagValue>::on_variant(),
                    )
                },
                default_variant_key: || {
                    <<$flag as $crate::FeatureFlag>::Value as $crate::FeatureFlagValue>::override_key(
                        &<<$flag as $crate::FeatureFlag>::Value as ::std::default::Default>::default(),
                    )
                },
                enabled_for_all: <$flag as $crate::FeatureFlag>::enabled_for_all,
                enabled_for_staff: <$flag as $crate::FeatureFlag>::enabled_for_staff,
                type_id: || std::any::TypeId::of::<$flag>(),
            }
        }
    };
}

#[derive(Default)]
pub struct FeatureFlagStore {
    staff: bool,
    server_flags: HashMap<String, String>,
    server_flags_received: bool,

    _settings_subscription: Option<Subscription>,
}

enum Decision {
    ForcedOn,
    Override(&'static str),
    Staff,
    Server,
    Default,
}

impl FeatureFlagStore {
    pub fn init(cx: &mut App) {
        let subscription = cx.observe_global::<SettingsStore>(|cx| {
            // Touch the global so anything observing `FeatureFlagStore` re-runs
            cx.update_default_global::<FeatureFlagStore, _>(|_, _| {});
        });

        cx.update_default_global::<FeatureFlagStore, _>(|store, _| {
            store._settings_subscription = Some(subscription);
        });
    }

    pub fn known_flags() -> impl Iterator<Item = &'static FeatureFlagDescriptor> {
        let mut seen = collections::HashSet::default();
        inventory::iter::<FeatureFlagDescriptor>().filter(move |d| seen.insert((d.type_id)()))
    }

    pub fn is_staff(&self) -> bool {
        self.staff
    }

    /// Whether feature flag overrides from settings should be honored.
    ///
    /// Overrides are a staff-only affordance, so non-staff users in release
    /// builds can't flip flags through `settings.json` or the settings UI.
    /// Debug builds are always treated as staff, and `ZED_DISABLE_STAFF`
    /// forces the user to be treated as non-staff for testing.
    pub fn overrides_enabled(&self) -> bool {
        self.staff_context()
    }

    /// Whether the current user is gated behind the staff rules: debug builds,
    /// a staff login, unless `ZED_DISABLE_STAFF` forces non-staff. This single
    /// predicate gates both overrides ([`Self::overrides_enabled`]) and the
    /// staff default, so the two can never disagree.
    fn staff_context(&self) -> bool {
        (cfg!(debug_assertions) || self.staff) && !*ZED_DISABLE_STAFF
    }

    /// The requested override key for a flag, if overrides are enabled for the
    /// current user. Overrides are a staff-only affordance.
    fn requested_override<'a>(&self, flag_name: &str, cx: &'a App) -> Option<&'a str> {
        if self.staff_context() {
            FeatureFlagsSettings::get_global(cx)
                .overrides
                .get(flag_name)
                .map(String::as_str)
        } else {
            None
        }
    }

    /// The single precedence decision shared by [`Self::try_flag_value`] and
    /// [`Self::resolved_key`], so the effective value and the settings UI can
    /// never drift. Order: `enabled_for_all`, a *valid* override, the staff
    /// default, then a server flag. An override that matches no variant reaches
    /// here as `None` and is ignored (treated as absent), not forced off.
    fn decide(
        &self,
        enabled_for_all: bool,
        enabled_for_staff: bool,
        matched_override_key: Option<&'static str>,
        server_present: bool,
    ) -> Decision {
        if enabled_for_all {
            return Decision::ForcedOn;
        }
        if self.staff_context() {
            if let Some(key) = matched_override_key {
                return Decision::Override(key);
            }
            if enabled_for_staff {
                return Decision::Staff;
            }
        }
        if server_present {
            return Decision::Server;
        }
        Decision::Default
    }

    pub fn server_flags_received(&self) -> bool {
        self.server_flags_received
    }

    pub fn set_staff(&mut self, staff: bool) {
        self.staff = staff;
    }

    pub fn update_server_flags(&mut self, staff: bool, flags: Vec<String>) {
        self.staff = staff;
        self.server_flags_received = true;
        self.server_flags.clear();
        for flag in flags {
            self.server_flags.insert(flag.clone(), flag);
        }
    }

    /// The user's override key for this flag, read directly from
    /// [`FeatureFlagsSettings`].
    pub fn override_for<'a>(flag_name: &str, cx: &'a App) -> Option<&'a str> {
        FeatureFlagsSettings::get_global(cx)
            .overrides
            .get(flag_name)
            .map(String::as_str)
    }

    /// Applies an override by writing to `settings.json`. The store's own
    /// `overrides` field will be updated when the settings-store observer
    /// fires. Pass the [`FeatureFlagValue::override_key`] of the variant
    /// you want forced.
    pub fn set_override(flag_name: &str, override_key: String, fs: Arc<dyn Fs>, cx: &App) {
        let flag_name = flag_name.to_owned();
        update_settings_file(fs, cx, move |content, _| {
            content
                .feature_flags
                .get_or_insert_default()
                .insert(flag_name, override_key);
        });
    }

    /// Removes any override for the given flag from `settings.json`. Leaves
    /// an empty `"feature_flags"` object rather than removing the key
    /// entirely so the user can see it's still a meaningful settings surface.
    pub fn clear_override(flag_name: &str, fs: Arc<dyn Fs>, cx: &App) {
        let flag_name = flag_name.to_owned();
        update_settings_file(fs, cx, move |content, _| {
            if let Some(map) = content.feature_flags.as_mut() {
                map.remove(&flag_name);
            }
        });
    }

    /// The resolved value of the flag for the current user. The precedence
    /// order lives once in [`Self::decide`], shared with [`Self::resolved_key`];
    /// an override that matches no variant is ignored, exactly as the UI shows.
    pub fn try_flag_value<T: FeatureFlag>(&self, cx: &App) -> Option<T::Value> {
        let requested = self.requested_override(T::NAME, cx);
        let matched_variant = requested.and_then(variant_from_key::<T::Value>);
        let matched_key = matched_variant.as_ref().map(|v| v.override_key());
        match self.decide(
            T::enabled_for_all(),
            T::enabled_for_staff(),
            matched_key,
            self.server_flags.contains_key(T::NAME),
        ) {
            Decision::ForcedOn | Decision::Staff => Some(T::Value::on_variant()),
            // `matched_variant` is `Some` here: `decide` returns `Override`
            // only when `matched_key` was `Some`, which requires a match.
            Decision::Override(_) => matched_variant,
            // Server flags carry presence only, so they resolve to the "on"
            // variant — the same mapping `resolved_key` applies. (`from_wire`
            // parses a variant the server never sends, so using it here was the
            // latent divergence CR-002 flagged.)
            Decision::Server => Some(T::Value::on_variant()),
            Decision::Default => None,
        }
    }

    /// Whether the flag resolves to its "on" value. Best for presence-style
    /// flags. For enum flags with meaningful non-default variants, prefer
    /// [`crate::FeatureFlagAppExt::flag_value`].
    pub fn has_flag<T: FeatureFlag>(&self, cx: &App) -> bool {
        self.try_flag_value::<T>(cx)
            .is_some_and(|v| v == T::Value::on_variant())
    }

    /// The UI-facing key for a flag. Shares the precedence in [`Self::decide`]
    /// with [`Self::try_flag_value`], then maps the decision to a display key
    /// (falling back to the [`Default`] variant so the UI always shows
    /// *something* selected).
    pub fn resolved_key(&self, descriptor: &FeatureFlagDescriptor, cx: &App) -> &'static str {
        let requested = self.requested_override(descriptor.name, cx);
        let matched = requested.and_then(|key| {
            (descriptor.variants)()
                .into_iter()
                .find(|v| v.override_key == key)
                .map(|v| v.override_key)
        });
        match self.decide(
            (descriptor.enabled_for_all)(),
            (descriptor.enabled_for_staff)(),
            matched,
            self.server_flags.contains_key(descriptor.name),
        ) {
            Decision::ForcedOn | Decision::Staff | Decision::Server => {
                (descriptor.on_variant_key)()
            }
            Decision::Override(key) => key,
            Decision::Default => (descriptor.default_variant_key)(),
        }
    }

    /// Whether this flag is forced on by `enabled_for_all` and therefore not
    /// user-overridable. The UI uses this to render the row as disabled.
    pub fn is_forced_on(descriptor: &FeatureFlagDescriptor) -> bool {
        (descriptor.enabled_for_all)()
    }

    /// Fallback used when the store isn't installed as a global yet (e.g. very
    /// early in startup). Matches the pre-existing default behavior.
    pub fn has_flag_default<T: FeatureFlag>() -> bool {
        if T::enabled_for_all() {
            return true;
        }
        cfg!(debug_assertions) && T::enabled_for_staff() && !*ZED_DISABLE_STAFF
    }
}

fn variant_from_key<V: FeatureFlagValue>(key: &str) -> Option<V> {
    V::all_variants()
        .iter()
        .find(|v| v.override_key() == key)
        .cloned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{EnumFeatureFlag, FeatureFlag, PresenceFlag};
    use gpui::UpdateGlobal;
    use settings::SettingsStore;

    struct DemoFlag;
    impl FeatureFlag for DemoFlag {
        const NAME: &'static str = "demo";
        type Value = PresenceFlag;
        fn enabled_for_staff() -> bool {
            false
        }
    }

    #[derive(Clone, Copy, PartialEq, Eq, Debug, EnumFeatureFlag)]
    enum Intensity {
        #[default]
        Low,
        High,
    }

    struct IntensityFlag;
    impl FeatureFlag for IntensityFlag {
        const NAME: &'static str = "intensity";
        type Value = Intensity;
        fn enabled_for_all() -> bool {
            true
        }
    }

    fn init_settings_store(cx: &mut App) {
        let store = SettingsStore::test(cx);
        cx.set_global(store);
        SettingsStore::update_global(cx, |store, _| {
            store.register_setting::<FeatureFlagsSettings>();
        });
    }

    fn set_override(name: &str, value: &str, cx: &mut App) {
        SettingsStore::update_global(cx, |store: &mut SettingsStore, cx| {
            store.update_user_settings(cx, |content| {
                content
                    .feature_flags
                    .get_or_insert_default()
                    .insert(name.to_string(), value.to_string());
            });
        });
    }

    #[gpui::test]
    fn server_flag_enables_presence(cx: &mut App) {
        init_settings_store(cx);
        let mut store = FeatureFlagStore::default();
        assert!(!store.has_flag::<DemoFlag>(cx));
        store.update_server_flags(false, vec!["demo".to_string()]);
        assert!(store.has_flag::<DemoFlag>(cx));
    }

    #[gpui::test]
    fn off_override_beats_server_flag(cx: &mut App) {
        init_settings_store(cx);
        let mut store = FeatureFlagStore::default();
        store.update_server_flags(false, vec!["demo".to_string()]);
        set_override(DemoFlag::NAME, "off", cx);
        assert!(!store.has_flag::<DemoFlag>(cx));
        assert_eq!(
            store.try_flag_value::<DemoFlag>(cx),
            Some(PresenceFlag::Off)
        );
    }

    #[gpui::test]
    fn enabled_for_all_wins_over_override(cx: &mut App) {
        init_settings_store(cx);
        let store = FeatureFlagStore::default();
        set_override(IntensityFlag::NAME, "high", cx);
        assert_eq!(
            store.try_flag_value::<IntensityFlag>(cx),
            Some(Intensity::Low)
        );
    }

    #[gpui::test]
    fn enum_override_selects_specific_variant(cx: &mut App) {
        init_settings_store(cx);
        let store = FeatureFlagStore::default();
        // Staff path would normally resolve to `Low`; the override pushes
        // us to `High` instead.
        set_override("enum-demo", "high", cx);

        struct EnumDemo;
        impl FeatureFlag for EnumDemo {
            const NAME: &'static str = "enum-demo";
            type Value = Intensity;
        }

        assert_eq!(store.try_flag_value::<EnumDemo>(cx), Some(Intensity::High));
    }

    /// An override key that matches no variant is *ignored*, not treated as a
    /// hard "off". (It previously returned `None`; the invalid-override-ignored
    /// semantic makes it fall through to the staff rule, matching the UI.)
    #[gpui::test]
    fn unknown_override_key_is_ignored(cx: &mut App) {
        init_settings_store(cx);
        let store = FeatureFlagStore::default();
        set_override("enum-demo", "nonsense", cx);

        struct EnumDemo;
        impl FeatureFlag for EnumDemo {
            const NAME: &'static str = "enum-demo";
            type Value = Intensity;
        }

        // Staff default (true) + debug build => the ignored override falls
        // through to the staff rule, resolving to the "on" variant (Low).
        assert_eq!(store.try_flag_value::<EnumDemo>(cx), Some(Intensity::Low));
    }

    #[gpui::test]
    fn on_override_enables_without_server_or_staff(cx: &mut App) {
        init_settings_store(cx);
        let store = FeatureFlagStore::default();
        set_override(DemoFlag::NAME, "on", cx);
        assert!(store.has_flag::<DemoFlag>(cx));
    }

    /// No rule applies, so the store's `try_flag_value` returns `None`. The
    /// `FeatureFlagAppExt::flag_value` path (used by most callers) falls
    /// back to [`Default`], which for `PresenceFlag` is `Off`.
    #[gpui::test]
    fn presence_flag_defaults_to_off(cx: &mut App) {
        init_settings_store(cx);
        let store = FeatureFlagStore::default();
        assert_eq!(store.try_flag_value::<DemoFlag>(cx), None);
        assert_eq!(PresenceFlag::default(), PresenceFlag::Off);
    }

    #[gpui::test]
    fn on_flags_ready_waits_for_server_flags(cx: &mut gpui::TestAppContext) {
        use crate::FeatureFlagAppExt;
        use std::cell::Cell;
        use std::rc::Rc;

        cx.update(|cx| {
            init_settings_store(cx);
            FeatureFlagStore::init(cx);
        });

        let fired = Rc::new(Cell::new(false));
        cx.update({
            let fired = fired.clone();
            |cx| cx.on_flags_ready(move |_, _| fired.set(true)).detach()
        });

        // Settings-triggered no-op touch must not fire on_flags_ready.
        cx.update(|cx| cx.update_default_global::<FeatureFlagStore, _>(|_, _| {}));
        cx.run_until_parked();
        assert!(!fired.get());

        // Server flags arrive — now it should fire.
        cx.update(|cx| cx.update_flags(true, vec![]));
        cx.run_until_parked();
        assert!(fired.get());
    }

    // ------------------------------------------------------------------
    // Resolution-equivalence oracle (Out of the Tar Pit trial).
    //
    // `try_flag_value` (typed, used for effective gating) and `resolved_key`
    // (descriptor, used by the settings UI) are two hand-maintained copies of
    // the same precedence ladder. These tests pin whether they agree, so a
    // later unification can be proven behaviour-preserving — or rejected.
    // ------------------------------------------------------------------

    use std::any::TypeId;

    struct PresNone;
    impl FeatureFlag for PresNone {
        const NAME: &'static str = "pres-none";
        type Value = PresenceFlag;
        fn enabled_for_staff() -> bool {
            false
        }
    }

    struct PresStaff;
    impl FeatureFlag for PresStaff {
        const NAME: &'static str = "pres-staff";
        type Value = PresenceFlag;
        fn enabled_for_staff() -> bool {
            true
        }
    }

    struct PresAll;
    impl FeatureFlag for PresAll {
        const NAME: &'static str = "pres-all";
        type Value = PresenceFlag;
        fn enabled_for_all() -> bool {
            true
        }
    }

    #[derive(Clone, Copy, PartialEq, Eq, Debug, EnumFeatureFlag)]
    enum Level {
        #[default]
        Low,
        High,
    }

    struct LvlNone;
    impl FeatureFlag for LvlNone {
        const NAME: &'static str = "lvl-none";
        type Value = Level;
    }

    struct LvlNonStaff;
    impl FeatureFlag for LvlNonStaff {
        const NAME: &'static str = "lvl-nonstaff";
        type Value = Level;
        fn enabled_for_staff() -> bool {
            false
        }
    }

    fn descriptor_of<T: FeatureFlag + 'static>() -> FeatureFlagDescriptor
    where
        T::Value: 'static,
    {
        FeatureFlagDescriptor {
            name: T::NAME,
            variants: || {
                T::Value::all_variants()
                    .iter()
                    .map(|v| FeatureFlagVariant {
                        override_key: v.override_key(),
                        label: v.label(),
                    })
                    .collect()
            },
            on_variant_key: || T::Value::on_variant().override_key(),
            default_variant_key: || T::Value::default().override_key(),
            enabled_for_all: T::enabled_for_all,
            enabled_for_staff: T::enabled_for_staff,
            type_id: || TypeId::of::<T>(),
        }
    }

    fn effective_key<T: FeatureFlag>(store: &FeatureFlagStore, cx: &App) -> &'static str {
        match store.try_flag_value::<T>(cx) {
            Some(v) => v.override_key(),
            None => T::Value::default().override_key(),
        }
    }

    fn assert_paths_agree<T: FeatureFlag + 'static>(store: &FeatureFlagStore, cx: &App, label: &str)
    where
        T::Value: 'static,
    {
        let d = descriptor_of::<T>();
        let via_ui = store.resolved_key(&d, cx);
        let via_value = effective_key::<T>(store, cx);
        assert_eq!(
            via_ui, via_value,
            "{label}: resolved_key={via_ui} != try_flag_value={via_value}"
        );
    }

    #[gpui::test]
    fn resolution_paths_agree_without_override(cx: &mut App) {
        init_settings_store(cx);
        for server_present in [false, true] {
            let mut store = FeatureFlagStore::default();
            if server_present {
                store.update_server_flags(
                    false,
                    vec![
                        PresNone::NAME.to_string(),
                        PresStaff::NAME.to_string(),
                        PresAll::NAME.to_string(),
                        LvlNone::NAME.to_string(),
                    ],
                );
            }
            assert_paths_agree::<PresNone>(&store, cx, "PresNone");
            assert_paths_agree::<PresStaff>(&store, cx, "PresStaff");
            assert_paths_agree::<PresAll>(&store, cx, "PresAll");
            assert_paths_agree::<LvlNone>(&store, cx, "LvlNone");
        }
    }

    #[gpui::test]
    fn resolution_paths_agree_with_valid_override(cx: &mut App) {
        init_settings_store(cx);
        set_override(PresNone::NAME, "on", cx);
        set_override(PresStaff::NAME, "off", cx);
        set_override(LvlNone::NAME, "high", cx);
        let store = FeatureFlagStore::default();
        assert_paths_agree::<PresNone>(&store, cx, "PresNone/on");
        assert_paths_agree::<PresStaff>(&store, cx, "PresStaff/off");
        assert_paths_agree::<LvlNone>(&store, cx, "LvlNone/high");
    }

    /// After the invalid-override-ignored fix, the two resolvers agree on the
    /// previously divergent state: an unmatched override on a staff-enabled
    /// flag falls through to the staff rule for *both* paths.
    #[gpui::test]
    fn invalid_override_with_enabled_for_staff_agrees(cx: &mut App) {
        if *ZED_DISABLE_STAFF {
            // Staff rule and overrides are force-disabled, so the prior
            // divergence was unreachable in this configuration anyway.
            return;
        }
        init_settings_store(cx);
        set_override(PresStaff::NAME, "nonsense", cx);
        let store = FeatureFlagStore::default();
        assert_eq!(store.resolved_key(&descriptor_of::<PresStaff>(), cx), "on");
        assert_eq!(
            store.try_flag_value::<PresStaff>(cx),
            Some(PresenceFlag::On)
        );
        assert_paths_agree::<PresStaff>(&store, cx, "PresStaff/invalid-override");
    }

    #[gpui::test]
    fn resolution_paths_agree_with_invalid_override(cx: &mut App) {
        init_settings_store(cx);
        for name in [
            PresNone::NAME,
            PresStaff::NAME,
            PresAll::NAME,
            LvlNone::NAME,
        ] {
            set_override(name, "nonsense", cx);
        }
        let store = FeatureFlagStore::default();
        assert_paths_agree::<PresNone>(&store, cx, "PresNone/invalid");
        assert_paths_agree::<PresStaff>(&store, cx, "PresStaff/invalid");
        assert_paths_agree::<PresAll>(&store, cx, "PresAll/invalid");
        assert_paths_agree::<LvlNone>(&store, cx, "LvlNone/invalid");
    }

    /// CR-002 pin: a server-delivered flag resolves to the "on" variant for
    /// *both* paths (previously the typed path went through `from_wire`, a
    /// mapping that happened to coincide but could drift). A non-staff flag is
    /// used so the server branch is actually reached.
    #[gpui::test]
    fn server_flag_resolves_to_on_variant_for_both_paths(cx: &mut App) {
        init_settings_store(cx);
        let mut store = FeatureFlagStore::default();
        store.update_server_flags(
            false,
            vec![PresNone::NAME.to_string(), LvlNonStaff::NAME.to_string()],
        );
        // PresenceFlag: on_variant == On.
        assert_eq!(store.try_flag_value::<PresNone>(cx), Some(PresenceFlag::On));
        assert_eq!(store.resolved_key(&descriptor_of::<PresNone>(), cx), "on");
        // Enum: on_variant == default (Low).
        assert_eq!(store.try_flag_value::<LvlNonStaff>(cx), Some(Level::Low));
        assert_eq!(
            store.resolved_key(&descriptor_of::<LvlNonStaff>(), cx),
            "low"
        );
        assert_paths_agree::<PresNone>(&store, cx, "PresNone/server");
        assert_paths_agree::<LvlNonStaff>(&store, cx, "LvlNonStaff/server");
    }
}
