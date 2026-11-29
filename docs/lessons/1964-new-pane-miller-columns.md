# #1964 — New tabs and panes lost Miller columns

Miller columns are a per-pane override (`millerLayersOverride`, #229), but a new
tab or split pane was created with no override, so it fell back to the Settings
layer count and dropped the columns the source pane had turned on (or off).
Everything a new pane inherits from its source pane now goes through
`state/pane-inheritance.ts::inheritPanePresentation`; add new per-pane view
choices there. Pass on the *choice* (`millerLayersChoice`, null while following
Settings), not the effective value, or a pane that tracks Settings stops doing so.
