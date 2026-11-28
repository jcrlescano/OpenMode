//! The engine: one worker thread that owns every endpoint and serialises all
//! device I/O (DECISIONS #2). Commands, hotplug, input reports and the poll
//! timer are multiplexed with `crossbeam_channel::select!`.
//!
//! Implemented in milestone 3.
