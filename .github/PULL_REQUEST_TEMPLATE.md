**What changed and why**


**How you checked it**
- [ ] `cargo test` passes in the crate(s) you touched
- [ ] `cargo clippy --all-targets -- -D warnings` is clean
- [ ] It runs against the simulated car (`hondascan -a sim scan`)

**Safety**
- [ ] What can be sent to a car is still allowlisted, with confirmations and hand-back intact (or this touches no car path)
- [ ] No VIN, capture or personal path is in the diff
