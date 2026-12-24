//! Arte de la pantalla de inicio. En cada pieza todas las líneas miden lo mismo.

pub const LEMA: &str = "El mismo fuego, traducido.";

pub const LETRERO: [&str; 6] = [
    "██╗███████╗██╗  ██╗ █████╗ ███╗   ██╗██████╗  █████╗ ██████╗ ",
    "██║██╔════╝██║ ██╔╝██╔══██╗████╗  ██║██╔══██╗██╔══██╗██╔══██╗",
    "██║███████╗█████╔╝ ███████║██╔██╗ ██║██║  ██║███████║██████╔╝",
    "██║╚════██║██╔═██╗ ██╔══██║██║╚██╗██║██║  ██║██╔══██║██╔══██╗",
    "██║███████║██║  ██╗██║  ██║██║ ╚████║██████╔╝██║  ██║██║  ██║",
    "╚═╝╚══════╝╚═╝  ╚═╝╚═╝  ╚═╝╚═╝  ╚═══╝╚═════╝ ╚═╝  ╚═╝╚═╝  ╚═╝",
];

/// Para paneles donde no cabe [`LETRERO`].
pub const LETRERO_CHICO: [&str; 3] = [
    "█ ▄▀▀▀ █ ▄▀ ▄▀▀▄ █▄ █ █▀▀▄ ▄▀▀▄ █▀▀▄",
    "█  ▀▀▄ █▀▄  █▀▀█ █ ▀█ █  █ █▀▀█ █▀█ ",
    "▀ ▀▀▀  ▀  ▀ ▀  ▀ ▀  ▀ ▀▀▀  ▀  ▀ ▀  ▀",
];

/// Logo a la altura de [`LETRERO`], en braille.
pub const LLAMA: [&str; 6] = [
    "   ⢀⣴⣷    ",
    " ⡀⢰⣿⣿⣿    ",
    "⢰⣷⣿⣿⢟⡉⣷⣤⡀ ",
    "⣿⣿⠟⣵⣿⣧⠹⣿⣿⣦",
    "⠹⣿⢸⣿⣿⣿⡇⢹⣿⡟",
    " ⠛⠣⢙⣿⣿⡡⠟⠛ ",
];

/// Logo a la altura de [`LETRERO_CHICO`] con el lema debajo.
pub const LLAMA_CHICA: [&str; 4] = [
    "  ⣠⣾⡀  ",
    "⢰⣼⣿⢟⢧⣀ ",
    "⣿⡟⣵⣿⡜⣿⣷",
    "⠘⠧⢻⣿⠇⠿⠃",
];
