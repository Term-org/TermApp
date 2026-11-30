//! The part of tn that is not in the help.

use std::collections::VecDeque;
use std::fs;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use termcore::{home, is_tty, var};

pub fn run(args: &[String]) -> i32 {
    match args.first().map(String::as_str) {
        None => say("there are no such easter egg in this app."),
        Some("-again") => say("There really no easter egg in this app."),
        Some("--again") => say("can you stop? There are no such easter egg."),
        Some("---again") => say("pls stop, if i give you some game can you go away?."),
        Some("----again") => {
            println!("alright, here is the game that you want:");
            println!("tn easter:run -really-run");
            0
        }
        Some("-really-run") => game(),
        Some(_) => say("there are no such easter egg in this app."),
    }
}

fn say(text: &str) -> i32 {
    println!("{}", text);
    0
}

// ------------------------------------------------------------------ terminal

struct Raw {
    saved: libc::termios,
}

impl Raw {
    fn new() -> Option<Raw> {
        unsafe {
            let mut t: libc::termios = std::mem::zeroed();
            if libc::tcgetattr(0, &mut t) != 0 {
                return None;
            }
            let saved = t;
            t.c_lflag &= !(libc::ICANON | libc::ECHO | libc::ISIG);
            t.c_iflag &= !(libc::IXON | libc::ICRNL);
            t.c_cc[libc::VMIN] = 0;
            t.c_cc[libc::VTIME] = 0;
            if libc::tcsetattr(0, libc::TCSANOW, &t) != 0 {
                return None;
            }
            Some(Raw { saved })
        }
    }
}

impl Drop for Raw {
    fn drop(&mut self) {
        unsafe {
            libc::tcsetattr(0, libc::TCSANOW, &self.saved);
        }
    }
}

struct Screen;

impl Screen {
    fn enter() -> Screen {
        print!("\x1b[?1049h\x1b[?25l\x1b[2J");
        flush();
        Screen
    }
}

impl Drop for Screen {
    fn drop(&mut self) {
        print!("\x1b[0m\x1b[?25h\x1b[?1049l");
        flush();
    }
}

fn flush() {
    use std::io::Write;
    let _ = std::io::stdout().flush();
}

fn term_size() -> (i32, i32) {
    let mut ws: libc::winsize = unsafe { std::mem::zeroed() };
    let result = unsafe { libc::ioctl(1, libc::TIOCGWINSZ, &mut ws) };
    if result == 0 && ws.ws_col > 0 && ws.ws_row > 0 {
        (ws.ws_col as i32, ws.ws_row as i32)
    } else {
        (80, 24)
    }
}

fn wait_input(ms: i32) -> bool {
    let mut fds = libc::pollfd { fd: 0, events: libc::POLLIN, revents: 0 };
    unsafe { libc::poll(&mut fds, 1, ms) > 0 }
}

fn read_byte() -> Option<u8> {
    let mut byte = 0u8;
    let n = unsafe { libc::read(0, &mut byte as *mut u8 as *mut libc::c_void, 1) };
    if n == 1 {
        Some(byte)
    } else {
        None
    }
}

// ------------------------------------------------------------------ the game

#[derive(Clone, Copy, PartialEq)]
enum Dir {
    Up,
    Down,
    Left,
    Right,
}

impl Dir {
    fn delta(self) -> (i32, i32) {
        match self {
            Dir::Up => (0, -1),
            Dir::Down => (0, 1),
            Dir::Left => (-1, 0),
            Dir::Right => (1, 0),
        }
    }

    fn opposite(self, other: Dir) -> bool {
        let (a, b) = self.delta();
        let (c, d) = other.delta();
        a == -c && b == -d
    }
}

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }

    fn below(&mut self, n: i32) -> i32 {
        (self.next() % n as u64) as i32
    }
}

struct Game {
    w: i32,
    h: i32,
    snake: VecDeque<(i32, i32)>,
    dir: Dir,
    next: Dir,
    food: (i32, i32),
    bonus: Option<((i32, i32), u32)>,
    eaten: u32,
    score: u32,
    best: u32,
    paused: bool,
    over: bool,
    rng: Rng,
    ascii: bool,
}

impl Game {
    fn new(w: i32, h: i32, best: u32, seed: u64, ascii: bool) -> Game {
        let mut game = Game {
            w,
            h,
            snake: VecDeque::new(),
            dir: Dir::Right,
            next: Dir::Right,
            food: (0, 0),
            bonus: None,
            eaten: 0,
            score: 0,
            best,
            paused: false,
            over: false,
            rng: Rng(seed),
            ascii,
        };
        game.reset();
        game
    }

    fn reset(&mut self) {
        let (cx, cy) = (self.w / 2, self.h / 2);
        self.snake.clear();
        for i in 0..3 {
            self.snake.push_back((cx - i, cy));
        }
        self.dir = Dir::Right;
        self.next = Dir::Right;
        self.bonus = None;
        self.eaten = 0;
        self.score = 0;
        self.paused = false;
        self.over = false;
        self.food = self.spawn();
    }

    fn level(&self) -> u32 {
        self.eaten / 5 + 1
    }

    fn tick(&self) -> Duration {
        let ms = 150i64 - 8 * (self.level() as i64 - 1);
        Duration::from_millis(ms.max(55) as u64)
    }

    fn free(&self, p: (i32, i32)) -> bool {
        !self.snake.iter().any(|&c| c == p)
            && p != self.food
            && !matches!(self.bonus, Some((b, _)) if b == p)
    }

    fn spawn(&mut self) -> (i32, i32) {
        for _ in 0..500 {
            let p = (self.rng.below(self.w), self.rng.below(self.h));
            if self.free(p) {
                return p;
            }
        }
        for y in 0..self.h {
            for x in 0..self.w {
                if self.free((x, y)) {
                    return (x, y);
                }
            }
        }
        (0, 0)
    }

    fn step(&mut self) {
        if !self.next.opposite(self.dir) {
            self.dir = self.next;
        }
        let (dx, dy) = self.dir.delta();
        let head = match self.snake.front() {
            Some(h) => *h,
            None => return,
        };
        let new = (head.0 + dx, head.1 + dy);
        if new.0 < 0 || new.1 < 0 || new.0 >= self.w || new.1 >= self.h {
            self.over = true;
            return;
        }
        let ate = new == self.food;
        let ate_bonus = matches!(self.bonus, Some((b, _)) if b == new);
        let tail = match self.snake.back() {
            Some(t) => *t,
            None => return,
        };
        let grows = ate || ate_bonus;
        if self.snake.iter().any(|&c| c == new) && !(new == tail && !grows) {
            self.over = true;
            return;
        }
        self.snake.push_front(new);
        if ate {
            self.eaten += 1;
            self.score += 10 * self.level();
            self.food = self.spawn();
            if self.eaten % 5 == 0 {
                let place = self.spawn();
                self.bonus = Some((place, 45));
            }
        } else if ate_bonus {
            self.score += 50 * self.level();
            self.bonus = None;
        } else {
            self.snake.pop_back();
        }
        if let Some((place, ttl)) = self.bonus {
            self.bonus = if ttl <= 1 { None } else { Some((place, ttl - 1)) };
        }
        if self.score > self.best {
            self.best = self.score;
        }
    }

    fn cell(&self, p: (i32, i32)) -> &'static str {
        let head = self.snake.front().copied();
        if Some(p) == head {
            return if self.ascii { "@@" } else { "\x1b[92m██\x1b[0m" };
        }
        if self.snake.iter().any(|&c| c == p) {
            return if self.ascii { "oo" } else { "\x1b[32m██\x1b[0m" };
        }
        if p == self.food {
            return if self.ascii { "()" } else { "\x1b[91m● \x1b[0m" };
        }
        if matches!(self.bonus, Some((b, _)) if b == p) {
            return if self.ascii { "**" } else { "\x1b[93m★ \x1b[0m" };
        }
        if self.ascii {
            "  "
        } else {
            "\x1b[90m· \x1b[0m"
        }
    }

    fn frame(&self) -> String {
        let mut out = String::from("\x1b[H");
        out.push_str(&format!(
            " TERM SNAKE   score {}   best {}   level {}\x1b[K\r\n",
            self.score,
            self.best,
            self.level()
        ));
        out.push_str(" arrows / wasd / hjkl move, p pause, q quit\x1b[K\r\n");
        out.push('┌');
        for _ in 0..self.w {
            out.push_str("──");
        }
        out.push_str("┐\x1b[K\r\n");
        for y in 0..self.h {
            out.push('│');
            for x in 0..self.w {
                out.push_str(self.cell((x, y)));
            }
            out.push_str("│\x1b[K\r\n");
        }
        out.push('└');
        for _ in 0..self.w {
            out.push_str("──");
        }
        out.push_str("┘\x1b[K\r\n");
        if self.over {
            out.push_str(" GAME OVER   r play again, q quit\x1b[K\r\n");
        } else if self.paused {
            out.push_str(" PAUSED   p continue\x1b[K\r\n");
        } else {
            out.push_str("\x1b[K\r\n");
        }
        out
    }
}

fn best_path() -> std::path::PathBuf {
    home().join(".term").join("easter-best")
}

fn load_best() -> u32 {
    fs::read_to_string(best_path()).ok().and_then(|t| t.trim().parse().ok()).unwrap_or(0)
}

fn save_best(score: u32) {
    let path = best_path();
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let _ = fs::write(path, score.to_string());
}

/// Reads every key that is waiting. True means quit.
fn handle_input(game: &mut Game) -> bool {
    while let Some(byte) = read_byte() {
        match byte {
            b'q' | b'Q' | 3 => return true,
            b'p' | b'P' | b' ' => {
                if !game.over {
                    game.paused = !game.paused;
                }
            }
            b'r' | b'R' => {
                if game.over {
                    game.reset();
                }
            }
            b'w' | b'W' | b'k' => game.next = Dir::Up,
            b's' | b'S' | b'j' => game.next = Dir::Down,
            b'a' | b'A' | b'h' => game.next = Dir::Left,
            b'd' | b'D' | b'l' => game.next = Dir::Right,
            0x1b => {
                if read_byte() == Some(b'[') {
                    match read_byte() {
                        Some(b'A') => game.next = Dir::Up,
                        Some(b'B') => game.next = Dir::Down,
                        Some(b'C') => game.next = Dir::Right,
                        Some(b'D') => game.next = Dir::Left,
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }
    false
}

fn game() -> i32 {
    if !is_tty(0) || !is_tty(1) {
        eprintln!("the game needs a terminal");
        return 1;
    }
    let (cols, rows) = term_size();
    if cols < 28 || rows < 14 {
        eprintln!("the terminal is too small for the game (it needs 28 columns and 14 rows)");
        return 1;
    }
    let _raw = match Raw::new() {
        Some(r) => r,
        None => {
            eprintln!("unable to read the terminal settings");
            return 1;
        }
    };
    let _screen = Screen::enter();

    let w = ((cols - 2) / 2).clamp(10, 36);
    let h = (rows - 6).clamp(8, 22);
    let ascii = var("TN_ASCII").as_deref() == Some("1");
    let seed = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(88_172_645_463_325_252)
        | 1;
    let mut game = Game::new(w, h, load_best(), seed, ascii);
    let mut saved = game.best;

    loop {
        print!("{}", game.frame());
        flush();

        let deadline = Instant::now() + game.tick();
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                break;
            }
            if wait_input((left.as_millis() as i32).max(1)) && handle_input(&mut game) {
                if game.best > saved {
                    save_best(game.best);
                }
                return 0;
            }
        }

        if !game.paused && !game.over {
            game.step();
            if game.over && game.best > saved {
                save_best(game.best);
                saved = game.best;
            }
        }
    }
}