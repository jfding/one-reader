use std::{env, fs, thread, time, io::Cursor};
use std::io::{self, Write};
use crossterm::{self, ExecutableCommand, event::{self, Event, KeyCode, KeyEvent}};
use crossterm::cursor::{MoveTo, Hide, Show};
use crossterm::style::{SetAttribute, SetForegroundColor, Color, ResetColor};
use crossterm::terminal::{Clear, ClearType, size};
use image::{ImageBuffer, Rgba, ImageFormat};
use rusttype::{Font, Scale};
use rand::Rng;

use base64::engine::general_purpose::STANDARD as BASE64_STD;
use base64::Engine;

// 应用程序版本信息
const VERSION: &str = "1.0.0";

// Color state for smooth color transitions
struct ColorState {
    current: (f32, f32, f32),  // RGB values (0.0-1.0)
    target: (f32, f32, f32),
    start: (f32, f32, f32),  // Starting color when transition begins
    progress: f32,  // 0.0 to 1.0, how far along the transition
    transition_speed: f32,  // How fast to transition (0.0-1.0 per character)
    chars_until_change: u32,  // Number of characters until next color change
}

impl ColorState {
    fn new() -> Self {
        let mut rng = rand::thread_rng();
        let initial = (
            rng.gen_range(0.0..1.0),
            rng.gen_range(0.0..1.0),
            rng.gen_range(0.0..1.0),
        );
        Self {
            current: initial,
            target: initial,
            start: initial,
            progress: 1.0,
            transition_speed: 0.12,  // Transition 12% per character for smoother effect
            chars_until_change: 0,  // Start with immediate change
        }
    }
    
    fn get_current_color(&self) -> (u8, u8, u8) {
        (
            (self.current.0 * 255.0) as u8,
            (self.current.1 * 255.0) as u8,
            (self.current.2 * 255.0) as u8,
        )
    }
    
    fn update(&mut self) {
        // Check if we should start a new transition
        if self.progress >= 1.0 {
            if self.chars_until_change == 0 {
                // Start a new color transition
                let mut rng = rand::thread_rng();
                self.start = self.current;  // Save current color as starting point
                self.target = (
                    rng.gen_range(0.0..1.0),
                    rng.gen_range(0.0..1.0),
                    rng.gen_range(0.0..1.0),
                );
                self.progress = 0.0;
                // Randomly decide when next color change should happen (between 5-15 characters)
                self.chars_until_change = rng.gen_range(5..16);
            } else {
                self.chars_until_change -= 1;
            }
        }
        
        // Smooth interpolation using ease-in-out curve for more natural transitions
        if self.progress < 1.0 {
            // Increment progress
            self.progress += self.transition_speed;
            
            // Clamp progress to 1.0
            let t = self.progress.min(1.0);
            
            // Ease-in-out cubic interpolation for smoother transitions
            let eased_t = if t < 0.5 {
                4.0 * t * t * t
            } else {
                1.0 - (-2.0 * t + 2.0).powi(3) / 2.0
            };
            
            // Interpolate between start and target using eased progress
            self.current = (
                self.start.0 + (self.target.0 - self.start.0) * eased_t,
                self.start.1 + (self.target.1 - self.start.1) * eased_t,
                self.start.2 + (self.target.2 - self.start.2) * eased_t,
            );
            
            // If we've reached the target, snap to it
            if self.progress >= 1.0 {
                self.current = self.target;
                self.progress = 1.0;
            }
        }
    }
}

// 嵌入字体数据直接到可执行文件中
const EMBEDDED_FONT_DATA: &[u8] = include_bytes!("../assets/font.ttf");
const CHINESE_FONT_DATA: &[u8] = include_bytes!("../assets/noto-sans-sc-regular.ttf");

// Check if a character is a Chinese character (CJK Unified Ideographs)
fn is_chinese_char(ch: char) -> bool {
    matches!(ch as u32,
        0x4E00..=0x9FFF |  // CJK Unified Ideographs
        0x3400..=0x4DBF |  // CJK Extension A
        0x20000..=0x2A6DF | // CJK Extension B
        0x2A700..=0x2B73F | // CJK Extension C
        0x2B740..=0x2B81F | // CJK Extension D
        0xF900..=0xFAFF |  // CJK Compatibility Ideographs
        0x2F800..=0x2FA1F   // CJK Compatibility Ideographs Supplement
    )
}

// Function to find a font that has a glyph for the given character
fn find_font_with_glyph<'a>(ch: char, fonts: &'a [Font<'a>]) -> Option<&'a Font<'a>> {
    // If it's a Chinese character, prioritize fonts from the end (Chinese fonts are added last)
    let font_order: Vec<usize> = if is_chinese_char(ch) {
        // For Chinese, check fonts in reverse order (Chinese font first)
        (0..fonts.len()).rev().collect()
    } else {
        // For non-Chinese, check fonts in normal order (English font first)
        (0..fonts.len()).collect()
    };
    
    let scale = Scale::uniform(48.0);
    
    for &idx in &font_order {
        let font = &fonts[idx];
        let glyph = font.glyph(ch);
        
        // Try to get the bounding box to verify the glyph exists
        let scaled_glyph = glyph.scaled(scale);
        let v_metrics = font.v_metrics(scale);
        
        // Try positioning with proper baseline
        let positioned = scaled_glyph.clone().positioned(rusttype::point(0.0, v_metrics.ascent));
        
        // Check if we can get a bounding box with non-zero dimensions
        if let Some(bounds) = positioned.pixel_bounding_box() {
            if bounds.width() > 0 && bounds.height() > 0 {
                return Some(font);
            }
        }
        
        // Also try at origin as a fallback check
        let test_positioned = scaled_glyph.positioned(rusttype::point(0.0, 0.0));
        if let Some(bounds) = test_positioned.pixel_bounding_box() {
            if bounds.width() > 0 && bounds.height() > 0 {
                return Some(font);
            }
        }
    }
    
    None
}

// Function to render a character to an image buffer using a TrueType font
// Tries multiple fonts until one has the glyph
fn render_char_to_image<'a>(ch: char, fonts: &'a [Font<'a>], width: u32, height: u32, color: (u8, u8, u8)) -> ImageBuffer<Rgba<u8>, Vec<u8>> {
    let mut img = ImageBuffer::new(width, height);
    let scale = Scale::uniform(144.0);
    
    // Find a font that has this character
    let font = if let Some(found_font) = find_font_with_glyph(ch, fonts) {
        found_font
    } else {
        // Fallback: for Chinese characters, prefer the last font (Chinese font)
        // For other characters, prefer the first font (English font)
        if is_chinese_char(ch) && fonts.len() > 1 {
            &fonts[fonts.len() - 1]  // Use Chinese font
        } else {
            &fonts[0]  // Use English font
        }
    };
    
    // Calculate text position to center it
    let v_metrics = font.v_metrics(scale);
    let glyph = font.glyph(ch).scaled(scale);
    
    // Position the glyph at the origin and then calculate centering
    let glyph = glyph.positioned(rusttype::point(0.0, v_metrics.ascent));
    
    if let Some(bounds) = glyph.pixel_bounding_box() {
        // Calculate center position
        let x_offset = (width as i32 - bounds.width()) / 2 - bounds.min.x;
        let y_offset = (height as i32 - bounds.height()) / 2 - bounds.min.y;
        
        // Draw the glyph
        glyph.draw(|px, py, opacity| {
            let x = x_offset + px as i32;
            let y = y_offset + py as i32;
            
            if x >= 0 && x < width as i32 && y >= 0 && y < height as i32 {
                let alpha = (opacity * 255.0) as u8;
                img.put_pixel(x as u32, y as u32, Rgba([color.0, color.1, color.2, alpha]));
            }
        });
    }
    
    img
}

// Function to display an image in the terminal using iTerm2 inline image protocol
// Centers the image both vertically and horizontally in the terminal
fn display_image_in_terminal<W: Write + ExecutableCommand>(img: &ImageBuffer<Rgba<u8>, Vec<u8>>, writer: &mut W) -> Result<(), Box<dyn std::error::Error>> {
    // Get terminal size
    let (term_width, term_height) = size()?;
    
    // Calculate center row (vertical centering)
    let center_row = term_height.saturating_sub(1) / 2;
    
    // Calculate center column (horizontal centering)
    // Terminal characters are typically 8-10 pixels wide, we'll use 9 as average
    // This is an approximation - actual character width depends on font settings
    let char_width_px = 9;
    let img_width_px = img.width();
    let img_width_chars = (img_width_px as f32 / char_width_px as f32).ceil() as u16;
    
    // Calculate center column: (terminal_width - image_width_in_chars) / 2
    let center_col = if img_width_chars < term_width {
        (term_width - img_width_chars) / 2
    } else {
        0  // If image is wider than terminal, start at column 0
    };
    
    // Move cursor to center position
    writer.execute(MoveTo(center_col, center_row))?;
    
    // Encode image as PNG
    let mut png_data = Vec::new();
    img.write_to(&mut Cursor::new(&mut png_data), ImageFormat::Png)?;
    
    // Send iTerm2 inline image escape sequence
    // The image will be displayed at the cursor position
    writer.write_all(b"\x1b]1337;File=inline=1:")?;
    writer.write_all(BASE64_STD.encode(&png_data).as_bytes())?;
    writer.write_all(b"\x07")?;
    writer.flush()?;
    
    Ok(())
}

// 配置结构体
struct Config {
    file_path: String,
    delay_ms: u64,
    show_help: bool,
    show_version: bool,
}

fn main() {
    if let Err(e) = run() {
        eprintln!("Error: {}", e);
        std::process::exit(1);
    }
}

fn run() -> Result<(), Box<dyn std::error::Error>> {
    // Parse command line arguments
    let config = parse_args()?;
    
    // Handle help and version requests
    if config.show_help {
        show_help();
        return Ok(());
    }
    
    if config.show_version {
        show_version();
        return Ok(());
    }
    
    let file_path = &config.file_path;
    let delay_ms = config.delay_ms;
    let delay = time::Duration::from_millis(delay_ms);

    let content = fs::read_to_string(file_path)?;
    let total_chars = content.chars().filter(|&c| c != '\n' && !([',', '，', '.', '。', '!', '！', '?', '？', ';', '；', ':', '：'].contains(&c))).count();

    let stdout = io::stdout();
    let mut handle = stdout.lock();
    
    // Initialize terminal for optimal reading experience
    crossterm::terminal::enable_raw_mode()?;
    handle.execute(Clear(ClearType::All))?;
    handle.execute(MoveTo(0, 0))?;
    handle.execute(Hide)?; // Hide cursor during reading
    handle.flush()?;
    
    // Display controls help
    writeln!(handle, "Reading Controls:")?;
    writeln!(handle, "\r  SPACE - Pause/Resume")?;
    writeln!(handle, "\r  +     - Increase speed")?;
    writeln!(handle, "\r  -     - Decrease speed")?;
    writeln!(handle, "\r  q     - Quit")?;
    writeln!(handle, "\r\nPress any key to start reading...")?;
    handle.flush()?;
    
    // Wait for user to press any key to start
    wait_for_any_key()?;
    
    handle.execute(Clear(ClearType::All))?;
    handle.execute(MoveTo(0, 0))?;
    handle.flush()?;
    
    let mut paused = false;
    let mut current_delay = delay;
    let mut last_speed_info_time: Option<time::Instant> = None;
    
    // Load fonts from embedded data - support both English and Chinese
    // Try to load both fonts, and use whichever ones successfully load
    let mut fonts = Vec::new();
    
    // Try to load the primary font
    if let Some(font) = Font::try_from_bytes(EMBEDDED_FONT_DATA) {
        fonts.push(font);
        eprintln!("Successfully loaded primary font ({} bytes)", EMBEDDED_FONT_DATA.len());
    } else {
        eprintln!("Warning: Failed to load primary font ({} bytes), trying Chinese font...", EMBEDDED_FONT_DATA.len());
    }
    
    // Try to load Chinese font
    if let Some(font) = Font::try_from_bytes(CHINESE_FONT_DATA) {
        fonts.push(font);
        eprintln!("Successfully loaded Chinese font ({} bytes)", CHINESE_FONT_DATA.len());
    } else {
        eprintln!("Warning: Failed to load Chinese font ({} bytes)", CHINESE_FONT_DATA.len());
    }
    
    // If no fonts loaded, that's a fatal error
    if fonts.is_empty() {
        eprintln!("Error: Failed to load any fonts!");
        eprintln!("Primary font data length: {} bytes", EMBEDDED_FONT_DATA.len());
        eprintln!("Chinese font data length: {} bytes", CHINESE_FONT_DATA.len());
        return Err("Font loading failed: no valid fonts could be loaded".into());
    }
    
    eprintln!("Loaded {} font(s), proceeding with character rendering...", fonts.len());
    
    // Initialize color state for smooth color transitions
    let mut color_state = ColorState::new();
    
    for ch in content.chars() {
        // Update color state for smooth transitions
        color_state.update();
        let current_color = color_state.get_current_color();
        // 处理换行符 - 添加适当的暂停以表示段落分隔
        if ch == '\n' {
            thread::sleep(current_delay * 2);
            continue;
        }
        
        // 处理引号 - 可以选择特殊显示或跳过
        if ch == '"' || ch == '“' || ch == '”' || ch == '‘' || ch == '’' {
            // 渲染引号图像
            let img = render_char_to_image(ch, &fonts, 300, 300, current_color);
            handle.execute(Clear(ClearType::All))?;
            display_image_in_terminal(&img, &mut handle)?;
            handle.flush()?;
            thread::sleep(current_delay / 2);
            continue;
        }
        
        // 处理强调标记《》
        if ch == '《' || ch == '》' {
            if ch == '《' {
                // 启用下划线和不同颜色以突出显示文本
                handle.execute(SetAttribute(crossterm::style::Attribute::Underlined))?;
                handle.execute(SetForegroundColor(Color::Cyan))?;
            } else {
                // 禁用特殊样式
                handle.execute(SetAttribute(crossterm::style::Attribute::NoUnderline))?;
                handle.execute(ResetColor)?;
            }
            continue;
        }

        // 处理标点符号并添加适当的暂停
        match ch {
            '，' => {
                // 逗号短暂暂停
                thread::sleep(current_delay/2);
                continue;
            }
            '.' | '。' => {
                // 句号正常暂停
                thread::sleep(current_delay);
                continue;
            }
            '！' | '!' => {
                // 感叹号稍长暂停
                thread::sleep(current_delay * 2);
                let img = render_char_to_image(ch, &fonts, 300, 300, current_color);
                handle.execute(Clear(ClearType::All))?;
                display_image_in_terminal(&img, &mut handle)?;
                handle.flush()?;
                continue;
            }
            '？' | '?' => {
                // 问号稍长暂停
                thread::sleep(current_delay * 2);
                let img = render_char_to_image(ch, &fonts, 300, 300, current_color);
                handle.execute(Clear(ClearType::All))?;
                display_image_in_terminal(&img, &mut handle)?;
                handle.flush()?;
                continue;
            }
            '；' | ';' => {
                // 分号中等暂停
                thread::sleep(current_delay * 3/2);
                continue;
            }
            ':' => {
                // 冒号中等暂停
                thread::sleep(current_delay * 3/2);
                continue;
            }
            _ => {
                // 不是特殊标点，继续处理
            }
        }

        // Check for user input to control reading
        if check_for_control_keys(&mut paused, &mut current_delay, &mut last_speed_info_time, &mut handle)? {
            // If user pressed 'q' to quit, exit the loop
            break;
        }
        
        // If paused, wait until unpaused
        while paused {
            if check_for_control_keys(&mut paused, &mut current_delay, &mut last_speed_info_time, &mut handle)? {
                // If user pressed 'q' to quit, exit the loop
                break;
            }
            thread::sleep(time::Duration::from_millis(100));
        }
        
        // 渲染字符到图像并显示
        let img = render_char_to_image(ch, &fonts, 300, 300, current_color);
        handle.execute(Clear(ClearType::All))?;
        display_image_in_terminal(&img, &mut handle)?;
        handle.flush()?;
        
        // 添加一个小的额外延迟使字符显示更平滑
        thread::sleep(current_delay / 2);

        // 等待下一个字符的间隔
        thread::sleep(current_delay / 2);
        
        // Check for control keys again before next character
        if check_for_control_keys(&mut paused, &mut current_delay, &mut last_speed_info_time, &mut handle)? {
            // If user pressed 'q' to quit, exit the loop
            break;
        }
        
        // Clear speed info after 2 seconds
        if let Some(last_time) = last_speed_info_time {
            if last_time.elapsed() > time::Duration::from_secs(2) {
                handle.execute(MoveTo(0, 1))?;
                handle.execute(Clear(ClearType::UntilNewLine))?;
                handle.execute(MoveTo(0, 0))?;
                handle.flush()?;
                last_speed_info_time = None;
            }
        }
    }
    
    // Reset terminal attributes before exiting
    handle.execute(MoveTo(0, 1))?;
    writeln!(handle, "\n\nReading complete! Total characters displayed: {}", total_chars)?;
    handle.execute(Clear(ClearType::FromCursorDown))?;
    handle.execute(ResetColor)?;
    handle.execute(SetAttribute(crossterm::style::Attribute::NoUnderline))?;
    handle.execute(SetAttribute(crossterm::style::Attribute::NoBold))?;
    handle.execute(Show)?;
    crossterm::terminal::disable_raw_mode()?;
    handle.flush()?;
    
    Ok(())
}

/// Checks for control key presses and handles them
fn check_for_control_keys(paused: &mut bool, delay: &mut time::Duration, last_speed_info_time: &mut Option<time::Instant>, handle: &mut impl Write) -> Result<bool, Box<dyn std::error::Error>> {
    if event::poll(time::Duration::from_millis(0))? {
        if let Event::Key(KeyEvent { code, .. }) = event::read()? {
            match code {
                KeyCode::Char(' ') => {
                    // Toggle pause/resume
                    *paused = !*paused;
                    if *paused {
                        handle.execute(MoveTo(0, 1))?;
                        write!(handle, "PAUSED - Press SPACE to resume")?;
                        handle.execute(Clear(ClearType::UntilNewLine))?;
                        handle.execute(MoveTo(0, 0))?;
                        handle.flush()?;
                    } else {
                        handle.execute(MoveTo(0, 1))?;
                        handle.execute(Clear(ClearType::UntilNewLine))?;
                        handle.execute(MoveTo(0, 0))?;
                        handle.flush()?;
                    }
                }
                KeyCode::Char('+') | KeyCode::Char('=') => {
                    // Increase speed (decrease delay)
                    let new_delay_ms = (*delay).as_millis().saturating_sub(10);
                    *delay = time::Duration::from_millis(new_delay_ms as u64);
                    show_speed_info(*delay, handle)?;
                    *last_speed_info_time = Some(time::Instant::now());
                }
                KeyCode::Char('-') | KeyCode::Char('_') => {
                    // Decrease speed (increase delay)
                    let new_delay_ms = (*delay).as_millis() + 10;
                    if new_delay_ms <= 1000 { // Limit maximum delay to 1 second
                        *delay = time::Duration::from_millis(new_delay_ms as u64);
                        show_speed_info(*delay, handle)?;
                        *last_speed_info_time = Some(time::Instant::now());
                    }
                }
                KeyCode::Char('q') | KeyCode::Esc => {
                    // Quit
                    return Ok(true);
                }
                _ => {}
            }
        }
    }
    Ok(false)
}

/// Shows current reading speed information
fn show_speed_info(delay: time::Duration, handle: &mut impl Write) -> Result<(), Box<dyn std::error::Error>> {
    let chars_per_second = (1000.0 / delay.as_millis() as f64).round();
    handle.execute(MoveTo(0, 1))?;
    write!(handle, "Speed: {:.0} chars/sec (Press +/- to adjust)", chars_per_second)?;
    handle.execute(Clear(ClearType::UntilNewLine))?;
    handle.execute(MoveTo(0, 0))?;
    handle.flush()?;
    Ok(())
}

/// Waits for any key press
fn wait_for_any_key() -> Result<(), Box<dyn std::error::Error>> {
    loop {
        if event::poll(time::Duration::from_millis(100))? {
            if let Event::Key(_) = event::read()? {
                break;
            }
        }
    }
    Ok(())
}

/// Parses command line arguments and returns a Config object
fn parse_args() -> Result<Config, Box<dyn std::error::Error>> {
    let args: Vec<String> = env::args().collect();
    
    // Default configuration
    let mut config = Config {
        file_path: String::new(),
        delay_ms: 100,
        show_help: false,
        show_version: false,
    };
    
    // Skip the program name (first argument)
    let mut i = 1;
    while i < args.len() {
        match args[i].as_str() {
            "-h" | "--help" => {
                config.show_help = true;
                break; // No need to process other arguments if help is requested
            }
            "-v" | "--version" => {
                config.show_version = true;
                break; // No need to process other arguments if version is requested
            }
            "-d" | "--delay" => {
                if i + 1 < args.len() {
                    config.delay_ms = args[i + 1].parse()?;
                    i += 2;
                } else {
                    return Err("Missing argument for --delay".into());
                }
            }
            _ => {
                // If not a flag, assume it's the file path
                if config.file_path.is_empty() {
                    config.file_path = args[i].clone();
                } else {
                    // If we already have a file path, show help
                    config.show_help = true;
                }
                i += 1;
            }
        }
    }
    
    // If no specific flags were provided and no file path was set, show help
    if !config.show_help && !config.show_version && config.file_path.is_empty() {
        config.show_help = true;
    }
    
    Ok(config)
}

/// Displays help information
fn show_help() {
    println!("one-reader v{}\n", VERSION);
    println!("A terminal-based single-character reading application for improved reading speed and comprehension.");
    println!("\nUsage:");
    println!("  one-reader <file_path> [options]");
    println!("\nOptions:");
    println!("  -h, --help             Show this help message and exit");
    println!("  -v, --version          Show version information and exit");
    println!("  -d, --delay <ms>       Set the delay between characters in milliseconds (default: 100)");
    println!("\nReading Controls:");
    println!("  SPACE - Pause/Resume reading");
    println!("  +     - Increase reading speed");
    println!("  -     - Decrease reading speed");
    println!("  q     - Quit the application");
    println!("Special Character Handling:");
    println!("  《》   - Text between these markers will be underlined and highlighted");
    println!("  Quotes  - Quotation marks will be displayed in yellow");
    println!("  !！    - Exclamation marks will be displayed in red with longer pause");
    println!("  ?？    - Question marks will be displayed in blue with longer pause");
    println!("  .。    - Periods will have normal pause");
    println!("  ，    - Commas will have shorter pause");
    println!("\nExamples:");
    println!("  one-reader document.txt");
    println!("  one-reader article.md --delay 80");
}

/// Displays version information
fn show_version() {
    println!("one-reader v{}", VERSION);
    println!("A terminal-based single-character reading application");
}