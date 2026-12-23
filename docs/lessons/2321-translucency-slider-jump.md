# #2321: Translucency Opacity jumped from half see-through at 99% to solid at 100%

- **Cause.** Light Floating Islands are tinted by a card of about 30% alpha and
  the window body's light coverage tops out at 0.275, so the curve alone ends
  near 50%. `material_opaque`, a 0/1 switch at exactly 100%, supplied the rest.
- **Fix.** `material_opaque` is a ramp: 0 up to 85%, smoothstep to 1 at 100%.
  The stylesheet already mixed the body by it, and the strip shade follows it.
  Values up to 85% (the migrated 81% included) keep their look.
- **Gotcha.** Tests checked the default, 81% and 100%, each correct alone. For a
  slider, assert that the painted result has no jump between adjacent steps.
