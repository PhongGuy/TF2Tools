//! Store favorites in the app: one global entity holding every store's starred items, and the
//! star button that toggles one.

use std::collections::HashMap;

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::{
    AnyElement, AnyWindowHandle, App, AppContext as _, Context, ElementId, Entity, Global,
    IntoElement, Task, WeakEntity, div,
};
use tf2tools_core::{Availability, Favorite, StoreItemId, StoreKind};

use crate::i18n::tr;
use crate::services::{OpError, run_blocking};
use crate::shell::toast::{ToastKind, toast};
use crate::widgets::Named as _;

type Key = (StoreKind, StoreItemId);

/// Every store's favorites, loaded once at startup and kept in step with each star click,
/// plus this session's availability checks of favorites the stores dropped.
pub struct Favorites {
    items: HashMap<Key, Favorite>,
    checks: HashMap<Key, Availability>,
    loaded: bool,
    // Writes still in flight; a read-back is applied only once none are, so it cannot undo one.
    pending: usize,
    _load: Option<Task<()>>,
}

struct FavoritesGlobal(Entity<Favorites>);

impl Global for FavoritesGlobal {}

impl Favorites {
    /// Installs the app-wide entity once and starts loading every store's favorites off the UI thread.
    pub fn install(cx: &mut App) -> Entity<Favorites> {
        if let Some(existing) = Self::global(cx) {
            return existing;
        }
        let entity = cx.new(|cx| {
            let read = run_blocking(cx, |s| {
                let mut all = Vec::new();
                for kind in StoreKind::ALL {
                    let kind_favorites = s
                        .store
                        .favorites(kind)
                        .map_err(|e| OpError::Internal(e.to_string()))?;
                    all.extend(kind_favorites);
                }
                Ok(all)
            });
            // A failed read leaves no stars rather than blocking the stores; it is only logged.
            let load = cx.spawn(async move |this: WeakEntity<Favorites>, cx| {
                let read = read.await;
                let _ = this.update(cx, |f, cx| {
                    match read {
                        Ok(all) => {
                            for favorite in all {
                                f.items.insert(key_of(&favorite), favorite);
                            }
                        }
                        Err(err) => tracing::warn!("could not read the favorites: {err}"),
                    }
                    f.loaded = true;
                    cx.notify();
                });
            });
            Self {
                items: HashMap::new(),
                checks: HashMap::new(),
                loaded: false,
                pending: 0,
                _load: Some(load),
            }
        });
        cx.set_global(FavoritesGlobal(entity.clone()));
        entity
    }

    /// The app's favorites entity, if installed.
    pub fn global(cx: &App) -> Option<Entity<Favorites>> {
        cx.try_global::<FavoritesGlobal>().map(|g| g.0.clone())
    }

    /// Whether the startup read has finished.
    pub fn is_loaded(&self) -> bool {
        self.loaded
    }

    /// Whether `kind`'s item `id` is starred.
    pub fn contains(&self, kind: StoreKind, id: &StoreItemId) -> bool {
        self.items.contains_key(&(kind, id.clone()))
    }

    /// The snapshot of `kind`'s starred item `id`.
    pub fn get(&self, kind: StoreKind, id: &StoreItemId) -> Option<&Favorite> {
        self.items.get(&(kind, id.clone()))
    }

    /// `kind`'s favorites, newest added first.
    pub fn of_kind(&self, kind: StoreKind) -> Vec<Favorite> {
        let mut found: Vec<Favorite> = self
            .items
            .values()
            .filter(|f| f.kind() == kind)
            .cloned()
            .collect();
        found.sort_by_key(|f| std::cmp::Reverse(f.added_at()));
        found
    }

    /// Flips the star now, writes in the background, and on failure flips back and toasts in `win`.
    pub fn toggle(&mut self, favorite: Favorite, win: AnyWindowHandle, cx: &mut Context<Self>) {
        let key = key_of(&favorite);
        let before = self.items.remove(&key);
        let starring = before.is_none();
        if starring {
            self.items.insert(key.clone(), favorite.clone());
        }
        self.pending += 1;
        cx.notify();
        // The write reads its store's favorites back, so the new star gets its stored time and page.
        let kind = key.0;
        let write = run_blocking(cx, move |s| {
            let wrote = if starring {
                s.store.favorite(&favorite)
            } else {
                s.store.unfavorite(kind, favorite.id()).map(|_| ())
            };
            wrote
                .and_then(|()| s.store.favorites(kind))
                .map_err(|e| OpError::Internal(e.to_string()))
        });
        cx.spawn(async move |this, cx| {
            let wrote = write.await;
            let _ = this.update(cx, |f, cx| {
                f.pending -= 1;
                match wrote {
                    Ok(stored) if f.pending == 0 => {
                        f.items.retain(|(k, _), _| *k != kind);
                        for favorite in stored {
                            f.items.insert(key_of(&favorite), favorite);
                        }
                    }
                    Ok(_) => {}
                    Err(err) => {
                        tracing::warn!("could not save a favorite: {err}");
                        match before {
                            Some(old) => f.items.insert(key, old),
                            None => f.items.remove(&key),
                        };
                        let _ = win.update(cx, |_, window, cx| {
                            toast(
                                window,
                                cx,
                                ToastKind::Error,
                                tr!("store_grid.favorites.save_failed"),
                                "",
                            )
                        });
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// This session's availability answer for `kind`'s favorite `id`, if checked.
    pub fn checked(&self, kind: StoreKind, id: &StoreItemId) -> Option<Availability> {
        self.checks.get(&(kind, id.clone())).copied()
    }

    /// Keeps `result` as `kind`'s favorite `id`'s answer for the rest of the session.
    pub fn record_check(&mut self, kind: StoreKind, id: StoreItemId, result: Availability) {
        self.checks.insert((kind, id), result);
    }
}

fn key_of(favorite: &Favorite) -> Key {
    (favorite.kind(), favorite.id().clone())
}

/// A ghost icon Button (`StarFill` when starred, else `Star`) named "Add to favorites" /
/// "Remove from favorites"; a click stops propagation, then toggles. Draws nothing without
/// the `Favorites` entity.
pub fn favorite_star(id: ElementId, favorite: Favorite, cx: &App) -> AnyElement {
    let Some(favorites) = Favorites::global(cx) else {
        return div().into_any_element();
    };
    let starred = favorites.read(cx).contains(favorite.kind(), favorite.id());
    let (icon, label) = if starred {
        (IconName::StarFill, tr!("store_grid.favorites.remove"))
    } else {
        (IconName::Star, tr!("store_grid.favorites.add"))
    };
    Button::new(id)
        .ghost()
        .icon(icon)
        .named(label)
        .on_click(move |_, window, cx| {
            // Kit buttons let clicks bubble, and the card behind would open its dialog.
            cx.stop_propagation();
            let win = window.window_handle();
            favorites.update(cx, |f, cx| f.toggle(favorite.clone(), win, cx));
        })
        .into_any_element()
}
