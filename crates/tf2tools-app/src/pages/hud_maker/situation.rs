//! The game situation menu on the HUD scene's strip: the class, health, ammo and charge, the
//! weapon held and the yes/no facts the preview shows the HUD in. It never edits the HUD.

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::popover::Popover;
use gpui_kit::component::slider::{Slider, SliderEvent, SliderState};
use gpui_kit::component::{ActiveTheme as _, Selectable as _, Sizable as _, h_flex, v_flex};
use gpui_kit::{
    Anchor, AnyElement, AppContext as _, Context, Entity, FontWeight, InteractiveElement as _,
    IntoElement, ParentElement as _, ScrollHandle, SharedString, StatefulInteractiveElement as _,
    Styled as _, Subscription, TestSupportExt as _, Window, div, px, rems,
};
use tf2tools_core::{GameSituation, MeterKind, SituationSwitch, TfClass, WeaponKind};

use super::HudMakerPage;
use super::tip::tipped;
use crate::i18n::names::{class_name, meter_name};
use crate::i18n::{format, tr};
use crate::ids;
use crate::widgets::scroll::{BAR_WIDTH, scroll_area};
use crate::widgets::{Named as _, label_width_at, labelled};

/// A number the situation menu sets with a slider.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SituationSlider {
    Health,
    Ammo,
    Charge,
}

impl SituationSlider {
    fn slug(self) -> &'static str {
        match self {
            SituationSlider::Health => "health",
            SituationSlider::Ammo => "ammo",
            SituationSlider::Charge => "charge",
        }
    }
}

// The yes/no facts by the menu's group: what is going on, and what the map and settings bring.
const NOW: [SituationSwitch; 5] = [
    SituationSwitch::Aiming,
    SituationSwitch::JustHit,
    SituationSwitch::Effect,
    SituationSwitch::Powerup,
    SituationSwitch::Typing,
];
const SETTINGS: [SituationSwitch; 2] = [SituationSwitch::Koth, SituationSwitch::Portrait];

const WEAPONS: [WeaponKind; 2] = [WeaponKind::Clip, WeaponKind::NoClip];

// A switch's words in the menu; a switch core adds later reads as the last one until keyed.
fn switch_label(sw: SituationSwitch) -> SharedString {
    match sw {
        SituationSwitch::Meter => tr!("hud_maker.situation.switch.meter"),
        SituationSwitch::Aiming => tr!("hud_maker.situation.switch.aiming"),
        SituationSwitch::Effect => tr!("hud_maker.situation.switch.effect"),
        SituationSwitch::Powerup => tr!("hud_maker.situation.switch.powerup"),
        SituationSwitch::Typing => tr!("hud_maker.situation.switch.typing"),
        SituationSwitch::Portrait => tr!("hud_maker.situation.switch.portrait"),
        SituationSwitch::JustHit => tr!("hud_maker.situation.switch.just_hit"),
        SituationSwitch::Koth | _ => tr!("hud_maker.situation.switch.koth"),
    }
}

fn weapon_label(w: WeaponKind) -> SharedString {
    match w {
        WeaponKind::Clip => tr!("hud_maker.situation.weapon.clip"),
        WeaponKind::NoClip | _ => tr!("hud_maker.situation.weapon.no_clip"),
    }
}

// How far a slider's handle and its hover ring reach past the track's end.
const THUMB_REACH: gpui_kit::Pixels = px(11.);

// The meter list's height cap, so 21 weapons never run the menu off a small window.
const METERS_HEIGHT: f32 = 300.;

// The menu's width, its last 16 px left to the scrollbar; the column of slider names, wide
// enough for the longest; an xsmall button's padding around its label.
const MENU_WIDTH: f32 = 320.;
const SLIDER_LABEL: f32 = 132.;
// The window height left to the bars above the menu and its own edge below, so it scrolls only
// in a window too short for it, and the least it shrinks to.
const MENU_CLEAR: f32 = 124.;
const MENU_LEAST: f32 = 200.;
const XS_PAD: f32 = 8.;

/// The menu's open flags (the menu and its meter list), their scroll positions and its three
/// sliders, which commit when let go.
pub(super) struct SituationMenu {
    open: bool,
    meters_open: bool,
    meters_scroll: ScrollHandle,
    body_scroll: ScrollHandle,
    sliders: [Entity<SliderState>; 3],
    _subscriptions: Vec<Subscription>,
}

impl SituationMenu {
    pub(super) fn new(window: &mut Window, cx: &mut Context<HudMakerPage>) -> SituationMenu {
        let s = GameSituation::default();
        let sliders = [
            (SituationSlider::Health, health_slider(&s)),
            (SituationSlider::Ammo, percent_slider(s.ammo_percent())),
            (SituationSlider::Charge, percent_slider(s.charge())),
        ]
        .map(|(which, state)| (which, cx.new(|_| state)));
        let subscriptions = (sliders.iter())
            .map(|(which, state)| {
                let which = *which;
                cx.subscribe_in(
                    state,
                    window,
                    move |page, _, ev: &SliderEvent, window, cx| {
                        if let SliderEvent::Release(v) = ev {
                            page.slide_situation(which, v.start(), window, cx);
                        }
                    },
                )
            })
            .collect();
        SituationMenu {
            open: false,
            meters_open: false,
            meters_scroll: ScrollHandle::new(),
            body_scroll: ScrollHandle::new(),
            sliders: sliders.map(|(_, state)| state),
            _subscriptions: subscriptions,
        }
    }

    fn slider(&self, which: SituationSlider) -> &Entity<SliderState> {
        &self.sliders[which as usize]
    }
}

// A group of the menu: its short heading over its choices, level with their text.
fn group(slug: &str, name: SharedString, choices: impl IntoElement) -> impl IntoElement {
    let heading = div().px_1().text_xs().font_weight(FontWeight::SEMIBOLD);
    v_flex()
        .flex_none()
        .gap_1()
        .child(labelled(
            heading,
            ids::hud_maker_situation_group(slug),
            name,
        ))
        .child(choices)
}

// Health runs from 1 to the class's overheal; the class decides the top, so it is rebuilt.
fn health_slider(s: &GameSituation) -> SliderState {
    SliderState::new()
        .min(1.)
        .max(f32::from(s.overheal_cap()))
        .step(1.)
        .default_value(f32::from(s.health()))
}

fn percent_slider(at: u8) -> SliderState {
    SliderState::new()
        .min(0.)
        .max(100.)
        .step(1.)
        .default_value(f32::from(at))
}

// A slider value as a whole number within `max`; a NaN reads as 0.
fn whole(v: f32, max: u16) -> u16 {
    if v.is_nan() {
        return 0;
    }
    v.round().clamp(0., f32::from(max)) as u16
}

impl HudMakerPage {
    /// The slider for `which` in the situation menu.
    pub fn situation_slider(&self, which: SituationSlider) -> Entity<SliderState> {
        self.situation_menu.slider(which).clone()
    }

    /// The situation menu's scroll handle.
    pub fn situation_scroll(&self) -> ScrollHandle {
        self.situation_menu.body_scroll.clone()
    }

    /// Shows the HUD in situation `s`, commits typed values first and stops playback; the
    /// sliders follow. Nothing in the HUD changes.
    pub fn set_situation(&mut self, s: GameSituation, window: &mut Window, cx: &mut Context<Self>) {
        self.flush(cx);
        let Some(editor) = self.editor_mut() else {
            return;
        };
        let class_changed = editor.situation().class() != s.class();
        editor.set_situation(s.clone());
        self.stop_playing();
        let [health, ammo, charge] = self.situation_menu.sliders.clone();
        if class_changed {
            health.update(cx, |st, cx| {
                *st = health_slider(&s);
                cx.notify();
            });
        } else {
            health.update(cx, |st, cx| st.set_value(f32::from(s.health()), window, cx));
        }
        ammo.update(cx, |st, cx| {
            st.set_value(f32::from(s.ammo_percent()), window, cx)
        });
        charge.update(cx, |st, cx| st.set_value(f32::from(s.charge()), window, cx));
        self.refresh(window, cx);
    }

    // A let-go slider sets its number in the situation.
    fn slide_situation(
        &mut self,
        which: SituationSlider,
        at: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(s) = self.editor().map(|e| e.situation().clone()) else {
            return;
        };
        let next = match which {
            SituationSlider::Health => s.with_health(whole(at, u16::MAX)),
            SituationSlider::Ammo => s.with_ammo_percent(whole(at, 100) as u8),
            SituationSlider::Charge => s.with_charge(whole(at, 100) as u8),
        };
        self.set_situation(next, window, cx);
    }

    // One button named for the class and health shown; its menu sets the situation.
    pub(super) fn situation_menu(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let s = self.editor()?.situation().clone();
        let trigger = Button::new(ids::HUD_MAKER_SITUATION)
            .outline()
            .small()
            .icon(IconName::ChevronsUpDown)
            .label(tr!(
                "hud_maker.situation.button",
                class = class_name(s.class()),
                health = s.health()
            ))
            .tooltip(tr!("hud_maker.situation.tip"));
        // A class or weapon pick closes the menu; a yes/no switch keeps it open, so several
        // combine in one trip.
        let pick = |id,
                    label: SharedString,
                    on: bool,
                    next: GameSituation,
                    closes: bool,
                    cx: &mut Context<Self>| {
            Button::new(id)
                .ghost()
                .xsmall()
                .label(label)
                .selected(on)
                .on_click(cx.listener(move |page, _, window, cx| {
                    page.situation_menu.open &= !closes;
                    page.set_situation(next.clone(), window, cx);
                }))
        };
        // Rows of buttons are collected on the heap: held by value they take over half a megabyte
        // of stack in a debug build.
        let classes = TfClass::ALL.into_iter().map(|c| {
            let next = s.clone().with_class(c);
            pick(
                ids::hud_maker_situation_class(c),
                class_name(c),
                s.class() == c,
                next,
                true,
                cx,
            )
        });
        let classes: Vec<_> = classes.collect();
        let weapons = WEAPONS.into_iter().map(|w| {
            let next = s.clone().with_weapon(w);
            pick(
                ids::hud_maker_situation_weapon(w),
                weapon_label(w),
                s.weapon() == w,
                next,
                true,
                cx,
            )
        });
        let weapons: Vec<_> = weapons.collect();
        let mut switch = |sw: SituationSwitch| {
            let on = s.is_on(sw);
            let next = s.clone().with_switch(sw, !on);
            pick(
                ids::hud_maker_situation_switch(sw),
                switch_label(sw),
                on,
                next,
                false,
                cx,
            )
        };
        let meter_switch = switch(SituationSwitch::Meter);
        let now: Vec<_> = NOW.into_iter().map(&mut switch).collect();
        let settings: Vec<_> = SETTINGS.into_iter().map(&mut switch).collect();
        // The minimal HUD is a model setting, not a moment, so it flips the editor's flag.
        let minmode = self.minmode();
        let minmode = Button::new(ids::HUD_MAKER_MINMODE)
            .ghost()
            .xsmall()
            .label(tr!("hud_maker.minmode.chip"))
            .selected(minmode)
            .on_click(cx.listener(move |page, _, window, cx| {
                page.set_minmode(!minmode, window, cx);
            }));
        let minmode = tipped(
            &ids::HUD_MAKER_MINMODE.into(),
            tr!("hud_maker.situation.minmode_tip"),
            minmode,
        );
        let muted = cx.theme().muted_foreground;
        let slider = |which: SituationSlider, label: SharedString, value: SharedString| {
            h_flex()
                .gap_1()
                .child(
                    div()
                        .flex_none()
                        .w(px(SLIDER_LABEL))
                        .px_1()
                        .text_xs()
                        .text_color(muted)
                        .child(label),
                )
                // The handle at either end reaches past the track, so the track is inset by
                // that much and the value sits clear of it.
                .child(
                    div().flex_1().px(THUMB_REACH).child(
                        div()
                            .id(ids::hud_maker_situation_slider(which.slug()))
                            .test_support()
                            .child(Slider::new(self.situation_menu.slider(which))),
                    ),
                )
                .child(labelled(
                    div().w_10().text_xs().text_color(muted),
                    ids::hud_maker_situation_value(which.slug()),
                    value,
                ))
        };
        let reset = Button::new(ids::HUD_MAKER_SITUATION_RESET)
            .ghost()
            .xsmall()
            .label(tr!("hud_maker.situation.reset"))
            .on_click(cx.listener(|page, _, window, cx| {
                page.situation_menu.open = false;
                page.situation_menu.meters_open = false;
                page.set_situation(GameSituation::default(), window, cx);
                page.set_meter(MeterKind::Plain, false, window, cx);
            }));
        // The meter row keeps its words only when they fit the menu's width, measured as drawn;
        // otherwise it shows a meter icon named with them.
        let meter = self.editor()?.meter();
        let words = tr!("hud_maker.situation.meter", name = meter_name(meter));
        let meter_row = Button::new(ids::HUD_MAKER_SITUATION_METER).ghost().xsmall();
        let meter_row = match label_width_at(&words, rems(0.75), window, cx)
            <= (px(MENU_WIDTH - XS_PAD) - BAR_WIDTH)
        {
            true => meter_row.label(words),
            false => meter_row.icon(IconName::BatteryMedium).named(words),
        };
        let meter_row = meter_row
            .selected(self.situation_menu.meters_open)
            .on_click(cx.listener(|page, _, _, cx| {
                page.situation_menu.meters_open = !page.situation_menu.meters_open;
                cx.notify();
            }));
        // Picking a meter also turns its switch on, so the part shows.
        let meters = (self.situation_menu.meters_open).then(|| {
            // A lazy iterator, not an array: 21 buttons by value overflow a debug stack.
            let items = MeterKind::ALL.into_iter().map(|kind| {
                Button::new(ids::hud_maker_situation_meter(kind))
                    .ghost()
                    .xsmall()
                    .label(meter_name(kind))
                    .selected(kind == meter)
                    .on_click(cx.listener(move |page, _, window, cx| {
                        page.situation_menu.open = false;
                        page.situation_menu.meters_open = false;
                        page.set_meter(kind, true, window, cx);
                    }))
            });
            let scroll = &self.situation_menu.meters_scroll;
            let list = v_flex()
                .id(ids::HUD_MAKER_SITUATION_METERS)
                .test_support()
                .max_h(px(METERS_HEIGHT))
                .track_scroll(scroll)
                .overflow_y_scroll()
                .gap_1()
                .items_start()
                .pr(BAR_WIDTH)
                .children(items);
            scroll_area(ids::HUD_MAKER_SITUATION_METERS_SCROLLBAR, scroll, list)
        });
        // The open meter list takes the menu's whole body, so its 21 rows have room.
        if let Some(meters) = meters {
            let body = v_flex()
                .w(px(MENU_WIDTH))
                .gap_2()
                .child(meter_row)
                .child(meters);
            return Some(self.situation_popover(trigger, body, cx));
        }
        let sliders = v_flex()
            .gap_1()
            .child(slider(
                SituationSlider::Health,
                tr!("hud_maker.situation.health"),
                s.health().to_string().into(),
            ))
            .child(slider(
                SituationSlider::Ammo,
                tr!("hud_maker.situation.ammo"),
                format::percent(u64::from(s.ammo_percent())),
            ))
            .child(slider(
                SituationSlider::Charge,
                tr!("hud_maker.situation.charge"),
                format::percent(u64::from(s.charge())),
            ));
        let scroll = &self.situation_menu.body_scroll;
        let tall = (window.viewport_size().height - px(MENU_CLEAR)).max(px(MENU_LEAST));
        let choices = || h_flex().flex_wrap().gap_1();
        let body = v_flex()
            .id(ids::HUD_MAKER_SITUATION_BODY)
            .test_support()
            .max_h(tall)
            .track_scroll(scroll)
            .overflow_y_scroll()
            .pr(BAR_WIDTH)
            .gap_2()
            .child(group(
                "class",
                tr!("hud_maker.situation.group.class"),
                choices().children(classes),
            ))
            .child(group(
                "levels",
                tr!("hud_maker.situation.group.levels"),
                sliders,
            ))
            .child(group(
                "weapon",
                tr!("hud_maker.situation.group.weapon"),
                choices()
                    .children(weapons)
                    .child(meter_switch)
                    .child(meter_row),
            ))
            .child(group(
                "now",
                tr!("hud_maker.situation.group.now"),
                choices().children(now),
            ))
            .child(group(
                "settings",
                tr!("hud_maker.situation.group.settings"),
                choices().children(settings).child(minmode),
            ))
            .child(div().flex_none().child(reset));
        let bar = ids::HUD_MAKER_SITUATION_BODY_SCROLLBAR;
        let body = scroll_area(bar, scroll, body).w(px(MENU_WIDTH));
        Some(self.situation_popover(trigger, body, cx))
    }

    // The menu's popover below its trigger, holding `body`.
    fn situation_popover(
        &self,
        trigger: Button,
        body: impl IntoElement,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let page = cx.entity().downgrade();
        Popover::new("hud-maker-situation")
            .anchor(Anchor::TopLeft)
            .open(self.situation_menu.open)
            .on_open_change(move |&open, _, cx| {
                let _ = page.update(cx, |page, cx| {
                    page.situation_menu.open = open;
                    // The next open shows the whole menu, not a list left open.
                    if !open {
                        page.situation_menu.meters_open = false;
                    }
                    cx.notify();
                });
            })
            .trigger(trigger)
            .child(body)
            .into_any_element()
    }
}
