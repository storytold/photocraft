//! Tests that change process-wide state the rest of the format tests rely on (the spill budget and
//! the scratch file). They live apart from `it` so they never share a process with tests whose
//! tiles would be evicted into, or destroyed in, the scratch file they rewrite.

mod scratch_retry;
