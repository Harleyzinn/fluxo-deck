# REVIEW: Deck (senior dev, static review, GUI never run)

Fixed:
- app.rs/focus.rs: pomodoro/timer only fired on Home/Foco/Sistema; on Notas/Config/Neural(paused) the alert waited for input. Now `next_deadline` schedules a wake-up.
- app.rs: sampler kept waking the UI every second while minimized (wants_repaint stayed true). Now off when minimized.
- store.rs/train.rs: `sanitize` ranges were wider than the UI sliders (lr, batch, speed, samples, l2, pomodoro). A hand-edited value outside the slider range could make `cfg != trainer.cfg` on every frame (rebuild/reset). Ranges now equal the sliders.
- store.rs: absurd/NaN `window_size`/`window_pos` in settings.json are dropped (could open an unusable window). Test added.

Checked, OK: no unwrap/expect/index panics found in nn, sysmon, store, timers (Instant uses saturating math, tz parse returns Err), empty-data UI paths; sysmon uses one mutex, poison-tolerant, no nested locks; atomic save + .bak, F11/Esc, window persistence, 5 datasets/4 activations/3 optimizers all wired; no unconditional repaint (Neural repaints only while playing; texture/plot work only in Neural, mini map on Home).

Left (not bugs / not verified):
- Alert banner repaints at ~8 fps until dismissed (needed for the pulse) on any tab.
- `⏭ Passo` ignores a divergence result (status only appears on play).
- Window restored off-screen after unplugging a monitor: only the "Redefinir" button / deleting settings.json helps.
- Idle CPU, emoji icons, monitor placement still need a real run.
