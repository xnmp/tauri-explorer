# The artifact service must not hard-code one provider's formats (#2190)

The host's plugin artifact service (`service_state/`) carried assumptions from
image generation v1 in several independent places: `seal()`, original-output
recovery, the retention check `retained_output_at()`, `rules::descriptor()`,
durable admission rules and receipt validation all required PNG, and
`receipt::Options` repeated the provider's option vocabulary with unknown
fields rejected.

#2184 allowed `video/mp4` in three of those places, but `rules::descriptor()`
still rejected every receipt carrying the video, so no MP4 could be delivered.
On a 0.40 host the seal was refused, the provider recorded success with
unavailable delivery, and the PNG-only retention check let GC delete the staged
video: a paid generation was lost. A narrow allow-list fix misses a site when
the rule is scattered.

Rules now:

- One table of verifiable output formats (`artifacts::OUTPUT_MEDIA_TYPES`,
  `output_format`). Every output check calls it. Inputs stay images
  (`rules::input_descriptor`). Videos record no width/height.
- `receipt::Options` validates the v1 fields as before and carries any other
  provider option opaquely (bounded scalars, `extra_valid`). Extras serialize
  after the v1 fields, so v1 requests keep their exact semantic digest: the
  golden test in `request.rs` pins it.
- Test a new output format through the whole store path: stage, seal,
  `observe_receipt`, retention and recovery (`service_state/tests.rs`), not just
  the sniffing function.
