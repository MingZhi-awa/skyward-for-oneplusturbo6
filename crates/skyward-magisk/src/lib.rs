//! What the phone's root keeps besides the system: the modules under
//! `/data/adb/modules`, and the applications the data partition holds. Both
//! are folders of the data partition, read and changed without the system
//! running, which is what the recovery is for.

pub mod apps;
pub mod modules;
