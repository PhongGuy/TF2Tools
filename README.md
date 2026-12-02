# TF2Tools

Set up your Team Fortress 2 HUD, hitsounds, killsounds, crosshairs and graphics in a few clicks, and find new ones from the community without leaving the app.

**[Download for Windows](https://github.com/PhongGuy/TF2Tools/releases/latest/download/TF2Tools.exe)** · **[Download for Linux](https://github.com/PhongGuy/TF2Tools/releases/latest/download/tf2tools-linux-x86_64.AppImage)**

![The HUD Store: community HUDs as cards, each ready to download](.github/readme/hud-store.webp)

TF2Tools is free and open source. It finds your game through Steam, puts what you pick into TF2's custom folder for you, and keeps everything you collect in one library, so switching back is one click.

This is TF2Tools 6, a native desktop app rebuilt from the ground up. It replaces the older TF2Tools, which ran inside a web browser engine; the new one is a regular app, lighter and quicker to use. The older app still lives on the [v4 branch](https://github.com/PhongGuy/TF2Tools/tree/v4), and its downloads are in the releases up to v4.8.0.

## What it does

### HUDs

Keep all your HUDs in one place and switch between them with one click. Add one with **Add HUD**, or drag its file onto the page. TF2 can only use one HUD at a time, so TF2Tools takes the old one out when you install another. If a HUD needs fonts you don't have, TF2Tools offers to install them. Get new HUDs from the HUD Store: the hand-picked list from hud-db, or everything on GameBanana. When a newer version of a HUD you got from the HUD Store is out, its card shows **Update**. If it has several files on GameBanana, you pick which one. On Linux, TF2Tools installs HUDs with lowercase file names, the way TF2 on Linux needs them.

![The HUDs page: the HUD in your game at the top, your library below](.github/readme/huds.webp)

### Hitsounds and killsounds

Add your own sounds with **Add Sound** or by dragging the files onto the page, or download them from the Sound Store, play them right in the app, and pick one as your hitsound and one as your killsound.

![The Sounds page: your hitsound and killsound at the top, your library below](.github/readme/sounds.webp)

### A crosshair for every weapon

Go class by class and give each weapon its own crosshair: one of TF2's own, an image of your own (add it with **Import**, or drag it onto the page), or one from the Crosshair Store. Small 32x32 crosshairs are scaled up so they show as one crosshair in the game.

![The Crosshairs page: a crosshair picked in the list and previewed over a map, above Scout's weapons](.github/readme/crosshairs.webp)

### mastercomfig addons

Install mastercomfig's addons from the Addon Store. The Addons page shows what you have and offers updates when mastercomfig releases new ones. Turning on Null-Canceling Movement sets up your movement keys for you, and turning it off puts them back.

![The Addon Store](.github/readme/addon-store.webp)

### Graphics

The Graphics page sets TF2's graphics with mastercomfig. Install mastercomfig in one click, update it when a new version is out, or let TF2Tools take over the copy you already have. Pick a preset on a scale from more frames to better looking, then change any setting with a switch, a few buttons or a list. A strip at the top shows how many changes you made from your preset and undoes any of them in one click. Search finds any setting, and a filter shows only the ones you changed. Pictures show what each value looks like, with a slider to compare the preset's look with yours and a zoom on the details. Every change saves at once and applies the next time TF2 starts.

![The Graphics page: the mastercomfig status row, the preset scale, the strip of changes from the High preset, and the settings with their pictures](.github/readme/graphics.webp)

### The stores

Browse sounds and crosshairs from GameBanana, preview sounds before you download them, open a sound pack with **Choose sounds** to hear every sound inside and download only the ones you want, search and sort the GameBanana stores, click a tag on a card or in its details to see everything with that tag, and filter the hand-picked HUDs. Star anything you like in any store and switch on **Favorites** to see only your starred items; if a store drops one, it waits under **No longer in the store** with a check of whether you can still download it. Next to its mastercomfig tab, the Addon Store has GameBanana tabs for skins, effects, GUIs, textures and game files, where a tag on an add-on's card or in its details shows everything in that tab with that tag. Install one from its details; if a download holds several versions, you pick which to install. TF2Tools checks your add-ons for updates once a day, and the Addons page lists them with Update. Uninstall takes an add-on out of TF2 and keeps it in your library, so Install puts it back without a download; Delete removes it for good. Files that failed GameBanana's virus scan, or are only a program, are refused, and add-ons are never changed while TF2 is running.

![The Sound Store](.github/readme/sound-store.webp)

![The Crosshair Store](.github/readme/crosshair-store.webp)

### Make your own crosshair

The Crosshair Maker lets you draw a crosshair pixel by pixel. Start from a shape such as a dot, a cross or a circle, or bring in a picture, then shape it with the pencil, lines, boxes and circles. The preview shows it over a map as you work. Save it, and it joins your crosshairs, ready to give to any weapon.

![The Crosshair Maker: a circle with a dot being drawn, with its preview over a map](.github/readme/crosshair-maker.webp)

### Make your own HUD

The HUD Maker shows your HUD the way the game draws it: in a fight, on the scoreboard, at the main menu and more. Click any part to move it, resize it, recolour it or hide it, or start from one of your HUDs with **Edit a copy**. Save it to your library and install it like any other HUD.

![The HUD Maker: the main menu with the Items button picked and its settings open beside it](.github/readme/hud-maker.webp)

### Maps

The Maps page lists the community maps from serveme.tf. Search them by name, sort them by name, by most played or by recently played, and download a map straight into your game. Remove a map you downloaded when you no longer need it.

Switch the page to GameBanana to browse the TF2 maps there. TF2Tools keeps GameBanana's map list on your computer and refreshes it in the background. Search the maps, sort them and pick a gamemode such as King of the Hill, Payload or Mann vs. Machine. Open a map to see its pictures, ratings and files, with a link to its GameBanana page, and install it with one click. A map pack lets you tick which of its maps to install. Show only your installed maps to see which ones have an update, then update or remove them from the same page. In preview, the Demos.tf page lists the newest demos from demos.tf and loads more as you scroll. Filter them by how far back to look, a tracked player, a format and a map, and click **Watch** to download a demo and open it in the 3D viewer, or the **Download demo** button beside it to save the `.dem` file wherever you choose. The page's Open demo button opens a `.dem` file of your own. The viewer lets you fly around the demo's map in 3D and watch the players run, crouch, jump and aim as their class models in RED and BLU, with play, pause, seek and speed controls, and a look sensitivity you set from the bar's options. The map shows its real textures and lighting, glass and water included, with its rocks, crates, barrels, trees, fences and other props in place and lit like in the game, under its real sky with the distant skybox scenery around it, with the resupply lockers, doors and other props the demo itself sends, and the players their class models, all read from your own TF2 install. If it can't read them, the map keeps a plain look and the players fall back to RED and BLU boxes. Press Space to watch a player from their eyes or from behind them, click the map or the bar's arrows for the next or previous player, or pick one from the bar's list of RED and BLU players. Every player holds their weapon in their hand, and from a player's eyes you see their arms and weapon as they shoot, reload, swing and switch, the way they saw it in the game. The players, their arms and their weapons wear their real RED and BLU textures from your TF2 install, and fall back to plain team colours when those can't be read. The players' rockets, pipes, stickies, arrows and flares fly as small shapes in their team's colour, a kill feed in the corner shows who killed whom with the game's own kill icons and stays right when you seek, and marks on the timeline show when each kill happened. If you don't have the demo's map, it downloads from serveme.tf first, with a progress bar. If serveme.tf doesn't have it, TF2Tools looks for exactly that map in its GameBanana map list and installs it, so it also shows on the Maps page.

![The Maps page on its GameBanana tab: community maps as cards, with search, sort and a gamemode filter](.github/readme/maps.webp)

![The 3D viewer from a Soldier's eyes on cp_sunshine: the striped lighthouse, the rocket on its hill and blue sky with clouds behind the town, his rocket launcher in hand](.github/readme/demo-viewer.webp)

### logs.tf stats

The logs.tf page shows your competitive stats from logs.tf. Paste your Steam profile link or Steam ID to track yourself, and add teammates the same way. Each player gets a table with a row per class and their averages, and below it a list of their logs with your own kills, assists, deaths, damage and damage taken in each. Click a class to see its weapons right under its row, with kills, damage and accuracy for each. Weapons go by their in-game names, read from your TF2 install, and each shows its kill feed icon, also read from your TF2 install. Click a column title to sort by it, and drag the range slider to look at only your most recent logs. Open a log to see it the way logs.tf shows it: the players, the kills between classes, the rounds and the events. When [demos.tf](https://demos.tf) has the match's demo, the log offers **View demo** to watch it in the Demos.tf page's 3D viewer, where **logs.tf** at the top takes you back to the log, and **Download demo** to save the `.dem` file, with a link to its demos.tf page. Give a player a nickname when you add them, or with the pencil beside their name, and opened logs call them by it. TF2Tools downloads your logs once and keeps their stats, so the page works offline. A full log you haven't opened for a week is cleared to save space and downloads again when you open it; Settings sets how long full logs are kept.

![The logs.tf page: a player's class averages, their most played class open on its weapons](.github/readme/logs-tf.webp)

### Profiles

Save your whole setup as a profile, for example one for competitive and one for casual, and switch it all at once. A profile holds your HUD, hitsound and killsound, crosshairs, mastercomfig graphics and add-ons. For each of them, choose **Set** to put your pick on, **None** to go back to TF2's own, or **Leave as is** to keep whatever you have when you switch.

**New profile** starts from what you have installed now, and nothing is saved until you press **Save**. Before a profile goes on, TF2Tools shows what will change. If something the profile needs is gone from your library, it says so there, and for a HUD, sound or crosshair from a store it links to the store page so you can get it again.

You can also add a HUD or a sound to a profile from its card with **Add to profile**, or send the selected crosshair to a profile from the Crosshairs page and pick its weapons there.

![The Profiles page](.github/readme/profiles.webp)

### Settings

Point TF2Tools at your game if it didn't find it, set the preview volume and refresh the stores. The Activity Log (**Logs** in the sidebar) lists what TF2Tools did, and TF2Tools checks for new versions of itself (see [Updates](#updates)). Choose the language TF2Tools speaks under **Language**: English, or Russian, Brazilian Portuguese, Spanish, German, French and Simplified Chinese in preview. Chinese text uses your system's Chinese font. Until you choose, TF2Tools starts in your system's language when it speaks it, and in English otherwise. Want TF2Tools in your language? See [Translations](CONTRIBUTING.md#translations). **Storage** shows how much room TF2Tools takes, kind by kind: your HUDs, sounds, crosshairs and add-ons, the logs.tf cache, the store data, the store images, the demos you downloaded to watch and temporary files, such as an update waiting to install. **Clear demo cache** frees that space; demos still downloading are kept. HUDs, crosshairs and GameBanana add-ons are kept compressed, in a fraction of the space, while your game still gets plain files.

![The Settings page: the preview volume, how often the stores refresh, and each store's last sync](.github/readme/settings.webp)

## Download and install

The download links on this page always fetch the newest TF2Tools for Windows or Linux. Older versions, TF2Tools 4 among them, stay on the [Releases page](https://github.com/PhongGuy/TF2Tools/releases).

### Windows

1. Download **[TF2Tools.exe](https://github.com/PhongGuy/TF2Tools/releases/latest/download/TF2Tools.exe)** and open it.
2. Windows may say **"Windows protected your PC"**, because TF2Tools isn't signed with a paid certificate. Click **More info**, then **Run anyway**.
3. The installer sets TF2Tools up for your Windows account. It doesn't ask for an administrator password.
4. Start TF2Tools from the Start menu or the desktop shortcut.

### Linux

Download one of these:

- **Ubuntu, Debian, Mint and similar:** **[tf2tools-linux-amd64.deb](https://github.com/PhongGuy/TF2Tools/releases/latest/download/tf2tools-linux-amd64.deb)**. Double-click it to open it in your software center, then click Install. TF2Tools appears in your app menu.
- **Any other distribution:** **[tf2tools-linux-x86_64.AppImage](https://github.com/PhongGuy/TF2Tools/releases/latest/download/tf2tools-linux-x86_64.AppImage)**. Right-click it, open Properties, allow it to run as a program, then double-click it. If it doesn't start, your system may be missing FUSE, which AppImages use; your distribution's help pages explain how to add it.

TF2Tools is built on Ubuntu 22.04, so it runs on that and newer systems.

### First start

TF2Tools looks for Team Fortress 2 in your Steam libraries. The badge at the top says **TF2 Connected** when it found the game. If it says **TF2 Not Found**, open **Settings**, click **Auto-detect** or **Browse** to your Team Fortress 2 folder, then **Save Settings**.

### Updates

TF2Tools tells you when a new version is out. On Windows and with the AppImage it updates itself in one click. With the `.deb`, it opens the release page so you can download the new one the same way. Before you update, **What's new** shows what changed in each version since yours.

## Quick start

1. Install TF2Tools and open it. Check that the badge at the top says **TF2 Connected**.
2. Open the **HUD Store**, pick a HUD and download it. It lands in **HUDs**, your library.
3. On the **HUDs** page, click **Install** on the HUD you want. Start TF2 and it's there.
4. Do the same for sounds in the **Sound Store** and **Sounds**, and give your weapons crosshairs on the **Crosshairs** page.
5. Happy with your setup? Save it as a profile on the **Profiles** page so you can switch back in one click.

TF2 reads its HUD, sounds and crosshairs when it starts, so restart the game to see a change.

## Coming from an older version

- **TF2Tools 5:** your library, profiles and settings carry over. TF2Tools 6 uses the same library and upgrades it the first time it opens. Once TF2Tools 6 has compressed your library, TF2Tools 5 can't read it any more. TF2Tools 6 also clears out the files TF2Tools 5's built-in browser left behind (about 250 MB on Linux), along with downloads and updates that a crash left half-finished.
- **TF2Tools 4:** TF2Tools 6 starts with an empty library, since it can't read TF2Tools 4's list. What TF2Tools 4 put in your game stays there until you replace it, and installing a HUD from TF2Tools 6 takes out the HUD you have now. On Windows, TF2Tools 6 installs next to TF2Tools 4 and takes over the desktop shortcut. Once you're happy, pick **Remove it** on the banner TF2Tools 6 shows when it finds TF2Tools 4, and TF2Tools 4 is removed without further questions. You can also remove it in Windows **Settings > Apps > Installed apps**: it's the TF2Tools entry with version 4.8.0.
- **Still want TF2Tools 4?** Its downloads stay on the [Releases page](https://github.com/PhongGuy/TF2Tools/releases) up to v4.8.0, and its code is on the [v4 branch](https://github.com/PhongGuy/TF2Tools/tree/v4).

## Privacy

No accounts, no ads, no tracking. TF2Tools goes online for the stores (GameBanana, GitHub and mastercomfig.com), for the Maps page (serveme.tf and GameBanana), for the logs.tf page (logs.tf, demos.tf for a log's demo, and Steam to look up a profile link), for the Demos.tf page (demos.tf, and serveme.tf or GameBanana for a demo's missing map) and to check GitHub for a new version of TF2Tools. Your library stays on your computer. The weapon icons in the crosshair list come from your own TF2 install.

## License

MIT, see [LICENSE](LICENSE). The bundled Inter font is under the SIL Open Font License, in `licenses/Inter-OFL.txt`. The icons come from Lucide and are under the ISC License, in `licenses/Lucide-ISC.txt`. The app carries these notices, and the ones below, inside itself and shows them under Settings, Licences.

### Where the content comes from

- **mastercomfig:** the addons in the Addon Store come from [mastercomfig](https://mastercomfig.com), Copyright (c) 2016-2026 mastercoms, under the MIT License, in `licenses/mastercomfig-MIT.txt`. TF2Tools is not made, sponsored, endorsed or licensed by, or affiliated with mastercomfig.
- **hud-db:** the hand-picked HUD list in the HUD Store comes from [hud-db](https://github.com/mastercomfig/hud-db), Copyright (c) 2024-2026 mastercomfig, under the MIT License, in `licenses/hud-db-MIT.txt`. Each HUD belongs to its authors.
- **GameBanana:** the HUDs, sounds, crosshairs and other items in the GameBanana stores come from [GameBanana](https://gamebanana.com), owned and run by GameBanana Co LLC. Each item belongs to the creators credited on its GameBanana page, and TF2Tools claims no rights to it. TF2Tools is not made, sponsored, endorsed or licensed by, or affiliated with GameBanana or GameBanana Co LLC.
- **serveme.tf:** the community map list on the Maps page, and its map files, come from [serveme.tf](https://serveme.tf). Each map belongs to its makers. TF2Tools is not made, sponsored, endorsed or licensed by, or affiliated with serveme.tf.
- **logs.tf:** the stats and logs on the logs.tf page come from [logs.tf](https://logs.tf). TF2Tools is not made, sponsored, endorsed or licensed by, or affiliated with logs.tf.
- **demos.tf:** the demos you download or watch from the logs.tf and Demos.tf pages come from [demos.tf](https://demos.tf). TF2Tools is not made, sponsored, endorsed or licensed by, or affiliated with demos.tf.
- **Built-in crosshairs:** made by players over many years. crosshair001 to crosshair200 are Kenney's [Crosshair Pack](https://kenney.nl/assets/crosshair-pack) (CC0). The cpma, ql, wings and similar sets come from [joshuawn's guide](https://www.teamfortress.tv/30866/guide-weapon-specific-custom-crosshairs), with crosshairs by Watson, Quik, povohat and RainofLight. crosshair1 to crosshair7 are Valve's own. We could not trace the makers of the rest; if you made one, open an issue and we will credit you or take it out. The full list is in `licenses/crosshairs-notice.txt`.
- **HUD Maker:** the HUD option data comes from CriticalFlaw's HUD editor project, under the MIT License, in `licenses/HUD-option-schemas-MIT.txt`.
- **RAR files:** TF2Tools opens RAR downloads with the rars library, under the Apache License 2.0, in `licenses/rars-Apache-2.0.txt`.

### Valve

Team Fortress 2, its weapon icons, its own crosshairs and other game artwork are the property of Valve Corporation. TF2Tools uses them with credit, in a free fan tool for players of the game. The weapon icons in the crosshair list are read from your own TF2 install.

Valve, the Valve logo, Steam, the Steam logo, Team Fortress and the Team Fortress logo are trademarks and/or registered trademarks of Valve Corporation in the U.S. and/or other countries. All other trademarks are property of their respective owners.

TF2Tools is not made, sponsored, endorsed or licensed by, or affiliated with Valve Corporation.

## For developers

TF2Tools 6 is written in Rust with [GPUI](https://www.gpui.rs/), the UI framework behind the Zed editor. There is no web view: `crates/tf2tools-core` holds the library, installs, file formats and store clients without any UI, and `crates/tf2tools-app` is the app.

To build and try it from source you need Rust 1.100 or newer, and on Linux the system libraries listed in [CONTRIBUTING.md](CONTRIBUTING.md#requirements). Then:

```bash
git clone https://github.com/PhongGuy/TF2Tools.git
cd TF2Tools
make demo     # runs against a throwaway library and a fake TF2 install
make check    # formatting, lints and the tests
```

`cargo run -p tf2tools-app` runs it against your real library and game instead. Building, testing, packaging and the screenshot script are all in [CONTRIBUTING.md](CONTRIBUTING.md).

Issues and pull requests from anyone are welcome. See [Sending a change](CONTRIBUTING.md#sending-a-change) for what to run first.
