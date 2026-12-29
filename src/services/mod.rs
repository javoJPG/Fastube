pub mod player;
pub mod tools;
pub mod youtube;

/// Evita que Windows abra una consola por cada proceso auxiliar.
const CREATE_NO_WINDOW: u32 = 0x0800_0000;
