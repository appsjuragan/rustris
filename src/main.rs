use std::io::{stdout, Write};
use std::time::{Duration, Instant};

// TUI and Terminal I/O
use crossterm::{
    cursor::{self, MoveTo},
    event::{self, Event, KeyCode, KeyEventKind}, // Explicitly use KeyEventKind
    queue,
    style::{Color, Print, SetBackgroundColor, SetForegroundColor},
    terminal::{self, EnterAlternateScreen, LeaveAlternateScreen},
};

// Randomization for 7-Bag
use rand::seq::SliceRandom;
use rand::thread_rng;

/// Alias for the standard IO Result type.
type Result<T> = std::io::Result<T>;

// --- 1. Constants and Configuration ---

/// Logical width of the Tetris playfield (Tetrion)
const PLAY_WIDTH: i8 = 10;
/// Logical height of the Tetris playfield (plus 2 invisible rows for spawns)
const PLAY_HEIGHT: i8 = 22; 
/// The height of the visible area
const VISIBLE_HEIGHT: i8 = 20;

/// Number of pieces to show in the Next Queue
const NEXT_PIECES_COUNT: usize = 3;

/// Base gravity drop interval in seconds (at level 0)
const BASE_DROP_INTERVAL: f64 = 1.0; 
/// Drop interval multiplier for soft drop
const SOFT_DROP_MULTIPLIER: f64 = 0.05;

/// The X offset on the screen where the game grid starts
const GRID_X_OFFSET: u16 = 5;
/// The Y offset on the screen where the game grid starts (skipping the invisible rows)
const GRID_Y_OFFSET: u16 = 2;
/// Each block is rendered as two characters wide for better aspect ratio
const BLOCK_RENDER_WIDTH: u16 = 2; 

// --- 2. Data Structures ---

/// Represents a single cell in the playfield.
#[derive(Clone, Copy, Debug)]
enum Cell {
    Empty,
    Occupied(TetrominoType),
}

/// The seven standard Tetromino types.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum TetrominoType {
    I, O, T, J, L, S, Z,
}

impl TetrominoType {
    /// Returns the standard color for the piece type.
    fn color(&self) -> Color {
        match self {
            TetrominoType::I => Color::Cyan,
            TetrominoType::O => Color::Yellow,
            TetrominoType::T => Color::Magenta,
            TetrominoType::J => Color::Blue,
            // Using a distinct orange/gold RGB color for L
            TetrominoType::L => Color::Rgb { r: 255, g: 165, b: 0 }, 
            TetrominoType::S => Color::Green,
            TetrominoType::Z => Color::Red,
        }
    }

    /// Returns the initial mino coordinates for the 0° rotation state.
    /// Coordinates are relative to the piece's center (0, 0).
    /// Format: (column_offset, row_offset)
    fn minos(&self) -> [(i8, i8); 4] {
        match self {
            TetrominoType::I => [(-1, 0), (0, 0), (1, 0), (2, 0)],
            TetrominoType::O => [(0, 0), (1, 0), (0, -1), (1, -1)],
            TetrominoType::T => [(-1, 0), (0, 0), (1, 0), (0, 1)],
            TetrominoType::J => [(-1, 0), (0, 0), (1, 0), (-1, 1)],
            TetrominoType::L => [(-1, 0), (0, 0), (1, 0), (1, 1)],
            TetrominoType::S => [(0, 0), (1, 0), (-1, 1), (0, 1)],
            TetrominoType::Z => [(-1, 0), (0, 0), (0, 1), (1, 1)],
        }
    }

    /// Generates a set of all 7 Tetromino types.
    fn all() -> [TetrominoType; 7] {
        [
            TetrominoType::I, TetrominoType::O, TetrominoType::T, TetrominoType::J, 
            TetrominoType::L, TetrominoType::S, TetrominoType::Z
        ]
    }
}

/// Super Rotation System (SRS) Wall Kick Data for Non-I pieces (J, L, T, S, Z).
const SRS_NON_I_KICKS: [[(i8, i8); 5]; 4] = [
    // 0 -> R: (Col, Row) changes
    [(0, 0), (-1, 0), (-1, 1), (0, -2), (-1, -2)],
    // R -> 2
    [(0, 0), (1, 0), (1, -1), (0, 2), (1, 2)],
    // 2 -> L
    [(0, 0), (1, 0), (1, 1), (0, -2), (1, -2)],
    // L -> 0
    [(0, 0), (-1, 0), (-1, -1), (0, 2), (-1, 2)],
];

/// Super Rotation System (SRS) Wall Kick Data for I piece.
const SRS_I_KICKS: [[(i8, i8); 5]; 4] = [
    // 0 -> R: (Col, Row) changes
    [(0, 0), (-2, 0), (1, 0), (-2, -1), (1, 2)],
    // R -> 2
    [(0, 0), (-1, 0), (2, 0), (-1, 2), (2, -1)],
    // 2 -> L
    [(0, 0), (2, 0), (-1, 0), (2, 1), (-1, -2)],
    // L -> 0
    [(0, 0), (1, 0), (-2, 0), (1, -2), (-2, 1)],
];


/// The active falling piece.
#[derive(Clone, Debug)]
struct ActivePiece {
    kind: TetrominoType,
    color: Color,
    // Current rotation state (0, 1, 2, 3) representing 0°, 90°, 180°, 270°
    orientation: i8, 
    // Grid coordinate of the piece's rotation center
    row: i8,
    col: i8,
}

impl ActivePiece {
    /// Gets the mino coordinates relative to the grid origin (0, 0).
    fn mino_positions(&self) -> [(i8, i8); 4] {
        // Get the base minos (0 degree) relative to the center (col_offset, row_offset)
        let base_minos = self.kind.minos();
        let mut minos = [(0, 0); 4];

        // Standard rotation map for 90 degree increments (x' = -y, y' = x for CW)
        let rotation_map = |(x, y): (i8, i8), orientation: i8| -> (i8, i8) {
            match orientation.rem_euclid(4) {
                0 => (x, y),       // 0 degrees
                1 => (-y, x),      // 90 degrees (R)
                2 => (-x, -y),     // 180 degrees (2)
                3 => (y, -x),      // 270 degrees (L)
                _ => unreachable!(),
            }
        };

        for (i, (rx, ry)) in base_minos.iter().enumerate() {
            let (rot_x, rot_y) = rotation_map((*rx, *ry), self.orientation);
            // Result is (row, col)
            minos[i] = (self.row + rot_y, self.col + rot_x);
        }

        minos
    }

    /// Rotates the piece by the given delta (1 for clockwise, -1 for counter-clockwise).
    fn rotated(&self, delta: i8) -> ActivePiece {
        let new_orientation = (self.orientation + delta).rem_euclid(4);
        ActivePiece {
            orientation: new_orientation,
            ..*self
        }
    }
}

/// Defines the state of the game engine.
#[derive(PartialEq)]
enum GamePhase {
    Menu, // Game starts here
    Playing,
    Paused,
    LineClearing,
    GameOver,
}

/// The main game state model.
struct GameState {
    phase: GamePhase,
    /// The Tetrion grid: rows of cells.
    grid: Vec<Vec<Cell>>,
    active_piece: ActivePiece,
    ghost_piece_row: i8,
    
    // Game metrics
    score: u64,
    level: u64,
    lines_cleared: u64,
    selected_level: u64, // User-selected starting level (1-5)

    // Piece management
    next_queue: Vec<TetrominoType>,
    held_piece: Option<TetrominoType>,
    can_hold: bool,
    
    // Timing and input
    last_update: Instant,
    drop_interval: f64, // Base time until next gravity drop
    time_since_last_drop: Duration,
    // New field to track the current frame's drop speed modifier
    current_drop_multiplier: f64, 
}

// --- 3. Engine Logic and Methods ---

impl GameState {
    fn new() -> Self {
        GameState {
            phase: GamePhase::Menu, // Start in the menu
            grid: vec![vec![Cell::Empty; PLAY_WIDTH as usize]; PLAY_HEIGHT as usize],
            active_piece: ActivePiece {
                kind: TetrominoType::I,
                color: Color::White,
                orientation: 0,
                row: 0,
                col: 0,
            },
            ghost_piece_row: 0,
            score: 0,
            level: 0,
            lines_cleared: 0,
            selected_level: 1, // Default difficulty
            next_queue: Vec::new(),
            held_piece: None,
            can_hold: true,
            last_update: Instant::now(),
            drop_interval: BASE_DROP_INTERVAL,
            time_since_last_drop: Duration::ZERO,
            current_drop_multiplier: 1.0, // Default to normal speed
        }
    }

    /// Resets state and starts the game with the selected level.
    fn start_game(&mut self) {
        self.phase = GamePhase::Playing;
        self.grid = vec![vec![Cell::Empty; PLAY_WIDTH as usize]; PLAY_HEIGHT as usize];
        self.score = 0;
        
        // Use selected_level as starting level
        self.level = self.selected_level; 
        // Set lines cleared to match the initial level for correct drop speed calculation
        self.lines_cleared = self.level * 10; 
        // Drop rate calculation: Level 1 has a rate of 0.9^1, Level 5 has 0.9^5.
        // Lower interval is faster.
        self.drop_interval = BASE_DROP_INTERVAL * 0.9_f64.powi(self.level as i32); 

        self.next_queue.clear();
        self.held_piece = None;
        self.can_hold = true;
        self.time_since_last_drop = Duration::ZERO;
        self.current_drop_multiplier = 1.0; // Reset speed state

        self.fill_next_queue();
        self.spawn_next_piece();
        self.calculate_ghost_piece();
    }

    /// Fills the Next Queue using the 7-bag randomizer.
    fn fill_next_queue(&mut self) {
        // Generate a new 7-bag
        let mut bag = TetrominoType::all();
        bag.shuffle(&mut thread_rng());
        self.next_queue.extend_from_slice(&bag);
    }

    /// Spawns the next piece from the queue.
    fn spawn_next_piece(&mut self) {
        if self.next_queue.len() < 7 {
            self.fill_next_queue();
        }

        let kind = self.next_queue.remove(0);
        
        // Initial spawn position: (Row: 1, Col: 4) for most pieces
        let (start_row, start_col) = match kind {
            // I and O pieces often spawn slightly differently to center them.
            TetrominoType::I => (1, 3), 
            TetrominoType::O => (1, 4),
            _ => (2, 4),
        };

        self.active_piece = ActivePiece {
            kind,
            color: kind.color(),
            orientation: 0,
            row: start_row,
            col: start_col,
        };
        self.can_hold = true; // Reset hold lock
        
        // Check for immediate game over (spawn collision)
        if self.check_collision(0, 0) {
            self.phase = GamePhase::GameOver;
        }
    }

    /// Checks if the active piece collides with boundaries or locked blocks at a given offset.
    fn check_collision(&self, row_offset: i8, col_offset: i8) -> bool {
        let piece_to_check = ActivePiece {
            row: self.active_piece.row + row_offset,
            col: self.active_piece.col + col_offset,
            ..self.active_piece
        };

        for (r, c) in piece_to_check.mino_positions().iter() {
            // 1. Boundary Check
            if *c < 0 || *c >= PLAY_WIDTH || *r >= PLAY_HEIGHT {
                return true; // Collision with side walls or floor
            }
            if *r < 0 {
                continue; // Allow pieces to be above the visible top boundary
            }

            // 2. Occupancy Check
            if *r >= 0 && *r < PLAY_HEIGHT && *c >= 0 && *c < PLAY_WIDTH {
                if let Cell::Occupied(_) = self.grid[*r as usize][*c as usize] {
                    return true; // Collision with a locked piece
                }
            }
        }
        false
    }

    /// Attempts to move the active piece. Returns true on success.
    fn try_move(&mut self, dr: i8, dc: i8) -> bool {
        if !self.check_collision(dr, dc) {
            self.active_piece.row += dr;
            self.active_piece.col += dc;
            self.calculate_ghost_piece();
            return true;
        }
        false
    }

    /// Attempts to rotate the active piece using the Super Rotation System (SRS).
    fn try_rotate(&mut self, delta: i8) -> bool {
        let initial_orientation = self.active_piece.orientation;
        let proposed_piece = self.active_piece.rotated(delta);

        // Map the rotation transition to the index (0, 1, 2, 3) in the kick table.
        // The kick table uses the starting orientation for CW rotations (delta=1)
        // and the resulting orientation for CCW rotations (delta=-1) to find the correct kick data.
        let transition_index = if delta == 1 {
            (initial_orientation % 4) as usize
        } else {
            (proposed_piece.orientation % 4) as usize
        };

        // Select the correct SRS kick table
        let kick_table = if self.active_piece.kind == TetrominoType::I {
            &SRS_I_KICKS
        } else {
            &SRS_NON_I_KICKS
        };

        let kick_set = &kick_table[transition_index];

        // Perform the 5 kick tests
        for (kc, kr) in kick_set.iter().copied() { // kc=Col Kick, kr=Row Kick
            // For CW rotation (delta=1), apply the kick directly as translation (+kc, +kr)
            // For CCW rotation (delta=-1), the reverse kick is needed, so invert the values (-kc, -kr)
            let dr = if delta == 1 { kr } else { -kr };
            let dc = if delta == 1 { kc } else { -kc };
            
            // Apply the kick offset and check for collision
            if !self.check_collision(dr, dc) {
                // Kick successful: apply rotation and translation
                self.active_piece.orientation = proposed_piece.orientation;
                self.active_piece.row += dr;
                self.active_piece.col += dc;
                self.calculate_ghost_piece();
                return true;
            }
        }
        false // All 5 checks failed
    }

    /// Locks the active piece into the grid and triggers line clearing.
    fn lock_piece(&mut self) {
        let kind = self.active_piece.kind;

        for (r, c) in self.active_piece.mino_positions().iter() {
            if *r >= 0 && *r < PLAY_HEIGHT && *c >= 0 && *c < PLAY_WIDTH {
                self.grid[*r as usize][*c as usize] = Cell::Occupied(kind);
            }
        }

        self.clear_lines();
        self.spawn_next_piece();
    }

    /// Efficient line clearing using a single-pass copy.
    fn clear_lines(&mut self) {
        let mut cleared_count = 0;
        let mut new_grid = Vec::with_capacity(PLAY_HEIGHT as usize);

        // 1. Collect non-full rows from bottom (highest row index) to top
        for r in (0..PLAY_HEIGHT as usize).rev() {
            let row = &self.grid[r];
            if row.iter().all(|cell| matches!(cell, Cell::Occupied(_))) {
                cleared_count += 1;
            } else {
                new_grid.push(row.clone());
            }
        }

        // 2. Reverse the collected rows (they were collected bottom-up)
        new_grid.reverse();
        
        // 3. Prepend empty rows (The "gravity" shift)
        let empty_row = vec![Cell::Empty; PLAY_WIDTH as usize];
        for _ in 0..cleared_count {
            new_grid.insert(0, empty_row.clone());
        }

        self.grid = new_grid;

        // 4. Update score and level
        if cleared_count > 0 {
            self.lines_cleared += cleared_count;
            self.update_score(cleared_count as usize);

            // Level up every 10 lines
            self.level = self.lines_cleared / 10;
            // Update drop interval based on level (simplified)
            self.drop_interval = BASE_DROP_INTERVAL * 0.9_f64.powi(self.level as i32); 
        }
    }

    /// Calculates score based on standard scoring formula.
    fn update_score(&mut self, lines: usize) {
        let base_points = match lines {
            1 => 40,
            2 => 100,
            3 => 300,
            4 => 1200,
            _ => 0,
        };
        self.score += base_points * (self.level + 1);
    }

    /// Simulates a hard drop, finding the lock position and scoring it.
    fn hard_drop(&mut self) {
        let start_row = self.active_piece.row;
        // Simulate downward movement until collision
        while self.try_move(1, 0) {}
        
        let rows_dropped = self.active_piece.row - start_row;
        // Hard drop points (2 points per cell dropped)
        self.score += rows_dropped as u64 * 2 * (self.level + 1); 

        self.lock_piece();
    }

    /// Toggles the held piece with the active piece.
    fn hold_piece(&mut self) {
        if !self.can_hold {
            return;
        }

        let piece_to_hold = self.active_piece.kind;
        
        match self.held_piece {
            Some(held_kind) => {
                self.held_piece = Some(piece_to_hold);
                self.spawn_specific_piece(held_kind);
            }
            None => {
                self.held_piece = Some(piece_to_hold);
                self.spawn_next_piece();
            }
        }
        self.can_hold = false;
        self.calculate_ghost_piece();
    }

    /// Spawns a specific piece (used by hold) and resets its orientation.
    fn spawn_specific_piece(&mut self, kind: TetrominoType) {
        let (start_row, start_col) = match kind {
            TetrominoType::I => (1, 3), 
            TetrominoType::O => (1, 4),
            _ => (2, 4),
        };

        self.active_piece = ActivePiece {
            kind,
            color: kind.color(),
            orientation: 0, // Reset orientation as per guideline
            row: start_row,
            col: start_col,
        };

        if self.check_collision(0, 0) {
            self.phase = GamePhase::GameOver;
        }
    }

    /// Calculates the row where the active piece will land (Ghost Piece).
    fn calculate_ghost_piece(&mut self) {
        let mut ghost_row = self.active_piece.row;

        // Simulate falling until collision
        while !self.check_collision(ghost_row + 1 - self.active_piece.row, 0) {
            ghost_row += 1;
        }
        self.ghost_piece_row = ghost_row;
    }

    /// The main game update loop. Handles gravity and timing.
    fn update(&mut self, delta_time: Duration) {
        match self.phase {
            GamePhase::Playing => {
                self.time_since_last_drop += delta_time;

                // Use the multiplier set during input processing for this frame
                let current_drop_interval = self.drop_interval * self.current_drop_multiplier;

                if self.time_since_last_drop.as_secs_f64() >= current_drop_interval {
                    // Score for soft drop: 1 point per cell dropped (if soft dropping)
                    if self.current_drop_multiplier < 1.0 {
                        self.score += (self.level + 1) * 1; 
                    }

                    self.time_since_last_drop = Duration::ZERO;
                    // Try to move down by 1. If it fails, lock the piece.
                    if !self.try_move(1, 0) {
                        self.lock_piece();
                    }
                }
            }
            _ => {} // Do nothing in other phases
        }
    }
}

// --- 4. TUI Renderer ---

struct TuiRenderer {
    stdout: std::io::Stdout,
}

impl TuiRenderer {
    fn new() -> Result<Self> {
        Ok(TuiRenderer {
            stdout: stdout(),
        })
    }

    /// Draw a single block (mino) at logical grid coordinates (r, c).
    fn draw_block(&mut self, r: i8, c: i8, color: Color, fill_char: &str) -> Result<()> {
        // Only draw blocks that are within the visible playfield area
        if r < PLAY_HEIGHT - VISIBLE_HEIGHT || r >= PLAY_HEIGHT || c < 0 || c >= PLAY_WIDTH {
            return Ok(());
        }

        // Translate logical coordinates to screen coordinates
        let screen_r = GRID_Y_OFFSET + (r - (PLAY_HEIGHT - VISIBLE_HEIGHT)) as u16;
        let screen_c = GRID_X_OFFSET + (c as u16) * BLOCK_RENDER_WIDTH;

        queue!(
            self.stdout,
            MoveTo(screen_c, screen_r),
            SetBackgroundColor(color),
            Print(fill_char),
            SetBackgroundColor(Color::Reset) // Reset background after drawing block
        )?;
        Ok(())
    }

    /// Draws a generic piece (active, ghost, next, or held)
    fn draw_piece(&mut self, piece: &ActivePiece, fill_char: &str, row_offset: i8, col_offset: i8) -> Result<()> {
        let piece_to_draw = ActivePiece {
            row: piece.row + row_offset,
            col: piece.col + col_offset,
            ..*piece
        };
        for (r, c) in piece_to_draw.mino_positions().iter() {
            self.draw_block(*r, *c, piece.color, fill_char)?;
        }
        Ok(())
    }

    /// Draws the main menu screen.
    fn render_menu(&mut self, state: &GameState) -> Result<()> {
        let grid_width_chars = PLAY_WIDTH as u16 * BLOCK_RENDER_WIDTH;
        let center_x = GRID_X_OFFSET + grid_width_chars / 2;
        let title_y = GRID_Y_OFFSET + 3;

        // Title
        let title_text = "R U S T R I S";
        queue!(self.stdout,
            SetForegroundColor(Color::Cyan),
            MoveTo(center_x - (title_text.len() as u16 / 2), title_y), Print(title_text),
            SetForegroundColor(Color::DarkGrey),
            MoveTo(center_x - 15, title_y + 1), Print("================================="),
            SetForegroundColor(Color::Reset)
        )?;

        // Instructions
        let instruction_y = title_y + 4;
        let inst1 = "Use UP/DOWN to select difficulty (Level 1-5).";
        let inst2 = "Press ENTER to start the game!";
        let inst3 = "Press ESC to exit the game."; 

        queue!(self.stdout,
            SetForegroundColor(Color::White),
            MoveTo(center_x - (inst1.len() as u16 / 2), instruction_y), Print(inst1),
            MoveTo(center_x - (inst2.len() as u16 / 2), instruction_y + 1), Print(inst2),
            MoveTo(center_x - (inst3.len() as u16 / 2), instruction_y + 2), Print(inst3),
        )?;

        // Difficulty Selector position adjusted
        let selector_y = instruction_y + 5; 
        for i in 1..=5 {
            let desc = match i {
                1 => "Easy (Slowest)",
                2 => "Normal",
                3 => "Challenging",
                4 => "Fast",
                5 => "Hardest (Fastest)",
                _ => "",
            };
            let line = format!(
                "[{}] Level {} - {}", 
                if state.selected_level == i as u64 { "X" } else { " " }, 
                i, 
                desc
            );
            queue!(self.stdout,
                MoveTo(center_x - (line.len() as u16 / 2), selector_y + i as u16),
                SetForegroundColor(if state.selected_level == i as u64 { Color::Yellow } else { Color::White }),
                Print(line),
            )?;
        }
        
        self.stdout.flush()?;
        Ok(())
    }


    /// Draw the main Tetris game state or the menu.
    fn render(&mut self, state: &mut GameState) -> Result<()> {
        // Clear the screen for full redraw 
        queue!(self.stdout, terminal::Clear(terminal::ClearType::All))?;

        match state.phase {
            GamePhase::Menu => {
                self.render_menu(state)?;
            }
            _ => {
                // --- 1. Draw the Tetrion Grid and Frame ---
        
                // Draw the frame around the visible grid (10x20)
                let visible_start_row = PLAY_HEIGHT - VISIBLE_HEIGHT;
                let grid_width_chars = PLAY_WIDTH as u16 * BLOCK_RENDER_WIDTH;
                let h_line = "═".repeat((grid_width_chars + 2) as usize);
                
                queue!(self.stdout, 
                    SetForegroundColor(Color::DarkGrey),
                    MoveTo(GRID_X_OFFSET - 1, GRID_Y_OFFSET - 1), 
                    Print(format!("╔{}╗", h_line)),
                )?;

                for r in 0..VISIBLE_HEIGHT as u16 {
                    let screen_r = GRID_Y_OFFSET + r;
                    queue!(self.stdout, 
                        MoveTo(GRID_X_OFFSET - 1, screen_r), Print("║"),
                        MoveTo(GRID_X_OFFSET + grid_width_chars, screen_r), Print("║"),
                    )?;
                }
                
                queue!(self.stdout, 
                    MoveTo(GRID_X_OFFSET - 1, GRID_Y_OFFSET + VISIBLE_HEIGHT as u16), 
                    Print(format!("╚{}╝", h_line)),
                    SetForegroundColor(Color::Reset),
                )?;


                // Draw locked blocks
                for r in visible_start_row..PLAY_HEIGHT {
                    for c in 0..PLAY_WIDTH {
                        if let Cell::Occupied(kind) = state.grid[r as usize][c as usize] {
                            self.draw_block(r, c, kind.color(), "██")?;
                        } else {
                            // Draw empty background with a faint color (e.g., black)
                            self.draw_block(r, c, Color::Black, "  ")?;
                        }
                    }
                }
                
                // --- 2. Draw Ghost Piece and Active Piece (if playing) ---
                if state.phase == GamePhase::Playing || state.phase == GamePhase::Paused {
                    // Draw ghost piece if it's not the same row as the active piece
                    if state.ghost_piece_row > state.active_piece.row {
                        let ghost_piece = ActivePiece {
                            row: state.ghost_piece_row,
                            ..state.active_piece.clone()
                        };
                        // Use a transparent-looking character for the ghost
                        self.draw_piece(&ghost_piece, "::", 0, 0)?; 
                    }

                    // --- 3. Draw Active Piece ---
                    self.draw_piece(&state.active_piece, "██", 0, 0)?;
                }


                // --- 4. Draw HUD (Score, Level, Lines) ---
                let hud_x = GRID_X_OFFSET + grid_width_chars + 4;
                queue!(self.stdout,
                    MoveTo(hud_x, 2), SetForegroundColor(Color::White), 
                    Print("Score:"), Print(format!("{: >10}", state.score)),
                    MoveTo(hud_x, 3), Print("Level:"), Print(format!("{: >10}", state.level)),
                    MoveTo(hud_x, 4), Print("Lines:"), Print(format!("{: >10}", state.lines_cleared)),
                )?;

                // --- 5. Draw Next Queue ---
                let mut current_y = 6;
                queue!(self.stdout, MoveTo(hud_x, current_y), Print("NEXT:"))?;
                current_y += 2;

                let next_queue_count = state.next_queue.len().min(NEXT_PIECES_COUNT);
                for i in 0..next_queue_count {
                    let kind = state.next_queue[i];
                    
                    // Draw the next piece scaled down and centered
                    for (r, c) in kind.minos().iter() {
                        // Offset to draw in the HUD area
                        let hud_r = current_y as i8 + *r;
                        let hud_c = hud_x as i8 + 10 + *c * 2; 

                        // Draw a simple 1-char block for next piece
                        queue!(self.stdout, 
                            MoveTo(hud_c as u16, hud_r as u16), 
                            SetBackgroundColor(kind.color()), 
                            Print("  "), // Draw as 2 chars for aspect ratio
                            SetBackgroundColor(Color::Reset)
                        )?;
                    }
                    current_y += 3;
                }

                // --- 6. Draw Hold Piece ---
                let hold_y = 17;
                queue!(self.stdout, MoveTo(hud_x, hold_y), Print("HOLD:"))?;
                if let Some(kind) = state.held_piece {
                    
                    // Draw the held piece
                    for (r, c) in kind.minos().iter() {
                        let hud_r = hold_y as i8 + 2 + *r;
                        let hud_c = hud_x as i8 + 10 + *c * 2; 

                        queue!(self.stdout, 
                            MoveTo(hud_c as u16, hud_r as u16), 
                            SetBackgroundColor(kind.color()), 
                            Print("  "),
                            SetBackgroundColor(Color::Reset)
                        )?;
                    }
                }
                
                // --- 7. Draw Game Messages (Paused/Game Over) ---
                match state.phase {
                    GamePhase::Paused => {
                        let msg = "  PAUSED  ";
                        queue!(self.stdout, 
                            SetBackgroundColor(Color::Rgb { r: 50, g: 50, b: 50 }), 
                            SetForegroundColor(Color::Yellow),
                            MoveTo(GRID_X_OFFSET + grid_width_chars / 2 - (msg.len() as u16 / 2), GRID_Y_OFFSET + VISIBLE_HEIGHT as u16 / 2),
                            Print(msg)
                        )?;
                    }
                    GamePhase::GameOver => {
                        let msg1 = " GAME OVER ";
                        let msg2 = "Press ENTER to return to MENU";
                         queue!(self.stdout, 
                            SetBackgroundColor(Color::Red), 
                            SetForegroundColor(Color::White),
                            MoveTo(GRID_X_OFFSET + grid_width_chars / 2 - (msg1.len() as u16 / 2), GRID_Y_OFFSET + VISIBLE_HEIGHT as u16 / 2),
                            Print(msg1),
                            SetBackgroundColor(Color::Black),
                            MoveTo(GRID_X_OFFSET + grid_width_chars / 2 - (msg2.len() as u16 / 2), GRID_Y_OFFSET + VISIBLE_HEIGHT as u16 / 2 + 1),
                            Print(msg2)
                        )?;
                    }
                    _ => {}
                }
            }
        }


        self.stdout.flush()?;
        Ok(())
    }
}

// --- 5. Main Loop and I/O Management ---

fn run() -> Result<()> {
    // 1. Terminal Setup (Enter Alternate Screen, Raw Mode, Hide Cursor)
    let mut renderer = TuiRenderer::new()?;
    terminal::enable_raw_mode()?;
    queue!(renderer.stdout, terminal::EnterAlternateScreen, cursor::Hide)?;

    let mut state = GameState::new();

    let mut last_frame = Instant::now();

    loop {
        let now = Instant::now();
        let delta_time = now.duration_since(last_frame);
        last_frame = now;

        // --- A. FRAME-BASED INPUT HANDLING ---

        // 1. Reset drop multiplier to normal gravity at the start of the frame.
        if state.phase == GamePhase::Playing {
            state.current_drop_multiplier = 1.0; 
        }

        // 2. Poll for events and process them
        if event::poll(Duration::from_millis(16))? {
            if let Event::Key(key_event) = event::read()? {
                match state.phase {
                    GamePhase::Menu => {
                        match key_event.code {
                            KeyCode::Esc | KeyCode::Char('q') => break, // Quit on ESC or 'q'
                            KeyCode::Up => {
                                // Decrease level, minimum is 1
                                state.selected_level = state.selected_level.saturating_sub(1).max(1);
                            }
                            KeyCode::Down => {
                                // Increase level, maximum is 5
                                state.selected_level = (state.selected_level + 1).min(5);
                            }
                            KeyCode::Enter => {
                                state.start_game();
                            }
                            _ => {}
                        }
                    }
                    GamePhase::Playing => {
                        // Soft Drop logic: If the key is pressed or repeating, set the multiplier.
                        // We don't need to handle Release, as the multiplier is reset to 1.0 
                        // at the start of every frame unless overridden here.
                        match (key_event.code, key_event.kind) {
                            (KeyCode::Down, KeyEventKind::Press | KeyEventKind::Repeat) => { 
                                state.current_drop_multiplier = SOFT_DROP_MULTIPLIER; 
                            }
                            
                            // Horizontal Movement (Press or Repeat for continuous movement - ARR)
                            (KeyCode::Left, KeyEventKind::Press | KeyEventKind::Repeat) => { state.try_move(0, -1); }
                            (KeyCode::Right, KeyEventKind::Press | KeyEventKind::Repeat) => { state.try_move(0, 1); }

                            // Instant Actions (ONLY on Press to prevent repeat spam)
                            (KeyCode::Up, KeyEventKind::Press) | 
                            (KeyCode::Char('x'), KeyEventKind::Press) => { state.try_rotate(1); } // Rotate CW
                            
                            (KeyCode::Char('z'), KeyEventKind::Press) => { state.try_rotate(-1); } // Rotate CCW
                            (KeyCode::Char('c'), KeyEventKind::Press) | 
                            (KeyCode::Char('C'), KeyEventKind::Press) => { state.hold_piece(); } // Hold
                            
                            (KeyCode::Char(' '), KeyEventKind::Press) => { state.hard_drop(); } // Hard Drop

                            // System Actions
                            (KeyCode::Esc, _) | (KeyCode::Char('q'), _) => break, // Quit
                            (KeyCode::Char('p'), KeyEventKind::Press) | 
                            (KeyCode::Char('P'), KeyEventKind::Press) => state.phase = GamePhase::Paused, // Pause
                            
                            _ => {} // Ignore other events
                        }
                    }
                    GamePhase::Paused => {
                        if key_event.kind == KeyEventKind::Press {
                            if key_event.code == KeyCode::Char('p') || key_event.code == KeyCode::Char('P') {
                                state.phase = GamePhase::Playing; // Unpause
                            } else if key_event.code == KeyCode::Esc {
                                break; // Quit
                            }
                        }
                    }
                    GamePhase::GameOver => {
                        if key_event.kind == KeyEventKind::Press {
                            if key_event.code == KeyCode::Enter {
                                // Return to main menu
                                state.phase = GamePhase::Menu;
                            } else if key_event.code == KeyCode::Esc {
                                break; // Quit application
                            }
                        }
                    }
                    _ => {}
                }
            } else if let Event::Resize(_, _) = event::read()? {
                // Re-render the full state on resize
            }
        }

        // --- B. Game Logic Update ---
        state.update(delta_time);

        // --- C. Rendering ---
        renderer.render(&mut state)?;
    }

    // 2. Terminal Cleanup (Show Cursor, Leave Alternate Screen, Disable Raw Mode)
    queue!(renderer.stdout, cursor::Show, terminal::LeaveAlternateScreen)?;
    terminal::disable_raw_mode()?;
    renderer.stdout.flush()?;

    Ok(())
}

fn main() {
    if let Err(e) = run() {
        // Ensure cleanup even on error
        let _ = terminal::disable_raw_mode();
        let mut stdout = stdout();
        let _ = queue!(stdout, cursor::Show, terminal::LeaveAlternateScreen);
        let _ = stdout.flush();
        eprintln!("Application error: {:?}", e);
    }
}
