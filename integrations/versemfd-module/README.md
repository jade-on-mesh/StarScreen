# StarScreen module for VerseMFD

A [VerseMFD](https://mfd.verseguide.com) module that lets VerseMFD feed StarScreen's physical
touchscreens. Today it forwards the values of VerseMFD's own **VerseGuide** module (location card,
directions, heading guide, sunrise and sunset) to the StarScreen bridge, which shows them on the
panels' MSN page as a VerseGuide card.

How the data moves, all on your PC: VerseGuide Desktop → VerseMFD's VerseGuide module → this module
→ `ws://127.0.0.1:2955` → the StarScreen bridge → the panels over USB. Nothing goes to the internet
or to other players. The module runs no game actions and presses no keys.

## Install

1. Add **StarScreen Touchscreens** from the
   [VerseMFD Marketplace](https://mfd.verseguide.com/#/marketplace/modules?open=starscreen-g4haf). Or, to try a copy of your
   own: copy the `starscreen-g4haf` folder into VerseMFD's modules folder (the **Your modules folder** button on
   VerseMFD's Add-ons tab opens it), then restart VerseMFD.
2. On the Add-ons tab, click **Review** on "StarScreen touchscreens" and **Allow and start**.
3. In StarScreen, open **Options**, turn on **VerseGuide through VerseMFD** and
   click **Save** (or start the bridge with `--versemfd`). If port 2955 is taken, set another in
   **Module port** and the same one in the module's settings.

The module asks for: telemetry limited to `plugins.verseguide` (the VerseGuide module's values),
the network address `127.0.0.1:2955`. It publishes nothing; its status line in VerseMFD says what it's doing.

## Status

VerseGuide (LordSkippy) has said VerseGuide's data may reach StarScreen through this module, reviewed
on VerseMFD's Marketplace, limited to `plugins.verseguide` and `127.0.0.1:2955`.

Version 1.0.0 is on the Marketplace as `starscreen-g4haf`, reviewed and approved on 30 December 2026. VerseMFD gives a
copy installed by hand empty VerseGuide values. 2.0.0, here, has a clearer
status line and the Marketplace's description; it goes up as an update later, and every version is reviewed.

To test a changed version before its review: mfd.verseguide.com/#/marketplace/access starts a 7-day test for a
module id once access is granted. Share it at mfd.verseguide.com/#/marketplace/share. VerseGuide's maps are made from CIG's game data
and aren't to be shared: StarScreen draws its own chart and only links to verseguide.com.
