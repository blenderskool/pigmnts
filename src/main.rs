pub mod utils;

use clap::{App, Arg, values_t};
use serde::Serialize;
use spinners::{Spinner, Spinners};
use termion::{color, style};
use prettytable::{Table, format, Row, cell, row};
use std::{time::Instant, process};
use image::{ImageReader, GenericImageView};
use pigmnts::{Pixels, color::{LAB, RGB, HSL}, weights, pigments_pixels};

/// Creates a vector of strings with elements added conditonally
///
/// # Example
/// ```
/// let myvec = conditional_vec![
///     is_item_1 => "Item 1",
///     is_item_2 => "Item 2"
/// ]
/// ```
macro_rules! conditional_vec {
    ($( $x:expr => $y:expr),*) => {
        {
            let mut temp_vec = Vec::new();
            $(
                if $x {
                    temp_vec.push(format!("{}", $y()));
                }
            )*
            temp_vec
        }
    };
}

/// Represents the color data extracted from an image.
#[derive(Serialize)]
pub struct ColorData {
    pub name: Option<String>,
    pub hex: Option<String>,
    pub rgb: Option<String>,
    pub hsl: Option<String>,
    pub lab: Option<String>,
}

impl ColorData{
    fn new() -> Self{
        Self { name: None, hex: None, rgb: None, hsl: None, lab: None }
    }
    fn set_rgb(&mut self, rgb: &RGB){
        self.rgb = Some(format!("{}, {}, {}", rgb.r, rgb.g, rgb.b));
    }
    fn set_hsl(&mut self, hsl: &HSL){
        self.hsl = Some(format!("{}, {}, {}", hsl.h*360.0, hsl.s*100.0, hsl.l*100.0));
    }
    fn set_lab(&mut self, lab: &LAB){
        self.lab = Some(format!("{}, {}, {}", lab.l, lab.a, lab.b));
    }
    fn set_name(&mut self, name: &str){
        self.name = Some(name.to_string());
    }
}

/// Represents the extracted color palette and related metadata for an image.
/// This struct holds both the image identifier (name, URI) and the computed color pallette.
#[derive(Serialize)]
pub struct ImageData {
    pub name: String,
    pub uri: String,
    pub colors: Vec<ColorData>,
    pub is_name: bool,
    pub is_hex: bool,
    pub is_rgb: bool,
    pub is_hsl: bool,
    pub is_lab: bool,
}

/// The top-level data structure containing extracted image color data.
/// This struct is passed to MiniJinja for template rendering.
#[derive(Serialize)]
pub struct ImagesData {
    pub images_data: Vec<ImageData>
}

/// Creates a color palette from image
///
/// Image is loaded from `image_path` and a palette of `count` colors are created
fn pigmnts(image_path: &str, count: u8) -> Result<(Vec<(LAB, f32)>, u128), Box<dyn std::error::Error>> {
    let mut img;

    if image_path.starts_with("http://") || image_path.starts_with("https://") {
        let mut res = reqwest::blocking::get(image_path)?;
        let mut buf: Vec<u8> = vec![];
        res.copy_to(&mut buf)?;
        img = image::load_from_memory(buf.as_slice())?;
    }
    else {
        img = ImageReader::open(image_path)?.decode()?;
    }

    img = img.resize(512, 512, image::imageops::FilterType::CatmullRom);

    // Start a timer
    let now = Instant::now();

    let pixels: Pixels = img
        .pixels()
        .map(|(_, _, pix)| LAB::from_rgb(pix[0], pix[1], pix[2]))
        .collect();

    let weightfn = weights::resolve_mood(&weights::Mood::Dominant);
    let mut output = pigments_pixels(&pixels, count, weightfn, None);

    // Sort the output colors based on dominance
    output.sort_by(|(_, a), (_, b)| b.partial_cmp(a).unwrap());

    return Ok((output, now.elapsed().as_millis()));
}

fn main() {
    let matches = App::new("Pigmnts")
        .version(env!("CARGO_PKG_VERSION"))
        .author(env!("CARGO_PKG_AUTHORS"))
        .about(env!("CARGO_PKG_DESCRIPTION"))
        .arg(Arg::with_name("count")
            .short("c")
            .long("count")
            .value_name("COUNT")
            .help("Number of colors in the palette")
            .multiple(true)
            .number_of_values(1)
            .takes_value(true))
        .arg(Arg::with_name("input")
            .help("Sets the input file to use")
            .value_name("FILE")
            .required(true)
            .multiple(true)
            .index(1))
        .arg(Arg::with_name("quiet")
            .short("q")
            .long("quiet")
            .visible_alias("silent")
            .help("Suppress the normal output"))
        .arg(Arg::with_name("hex")
            .short("x")
            .long("hex")
            .help("Enable Hex code output of colors"))
        .arg(Arg::with_name("rgb")
            .short("r")
            .long("rgb")
            .help("Enable RGB output of colors"))
        .arg(Arg::with_name("hsl")
            .short("s")
            .long("hsl")
            .help("Enable HSL output of colors"))
        .arg(Arg::with_name("lab")
            .short("l")
            .long("lab")
            .help("Enable L*AB output of colors"))
        .arg(Arg::with_name("dominance")
            .short("d")
            .long("dominance")
            .help("Enable dominance percentage of colors"))
        .arg(Arg::with_name("name")
            .short("n")
            .long("name")
            .help("Enable nearest names of colors"))
        .arg(Arg::with_name("html")
            .short("g")
            .long("html")
            .help("Generate HTML file for viewing in the browser."))
        .get_matches();

    let image_paths = matches.values_of("input").unwrap();
    let mut counts = values_t!(matches, "count", u8).unwrap_or(Vec::new());
    let is_quiet = matches.is_present("quiet");
    let is_rgb = matches.is_present("rgb");
    let is_hsl = matches.is_present("hsl");
    let is_lab = matches.is_present("lab");
    let is_dom = matches.is_present("dominance");
    let is_name = matches.is_present("name");
    let mut is_hex = matches.is_present("hex");
    let is_html = matches.is_present("html");

    // Hex format is enabled when other formats are disabled
    if !is_rgb && !is_hsl & !is_lab {
        is_hex = true;
    }

    // Fill the default count value (5) for every input file if not specified
    loop {
        let diff: i8 = image_paths.len() as i8 - counts.len() as i8;
        if diff > 0 {
            counts.push(5);
        } else {
            break;
        }
    }

    if is_html {
        let mut images_data= ImagesData{images_data: Vec::new()};
        // Enumerate through each image_path and generate palettes
        for (i, image_path) in image_paths.enumerate() {
            let mut sp: Option<Spinner> = None; 
            if !is_quiet{
                print!("{}{}Creating a palette of ", color::Fg(color::White), style::Bold);
                print!("{}{} ", color::Fg(color::Blue), counts[i]);
                print!("{}colors from ", color::Fg(color::White));
                println!("{}{}{}", color::Fg(color::Blue), image_path, style::Reset);
                
                // Show the spinner in the terminal
                sp = Some(Spinner::new(Spinners::Dots, String::default()));
            }
            let (result, time) = pigmnts(image_path, counts[i])
                .unwrap_or_else(|err| {
                    if is_quiet{
                        eprintln!("Problem creating palette: {}", err);
                    }else{
                        eprintln!(
                            "{}{}Problem creating palette:{} {}",
                            color::Fg(color::Red),
                            style::Bold,
                            style::Reset,
                            err
                        );
                    }
                    process::exit(1);
                });

                // Stop the spinner
                if let Some(sp) = sp {
                    sp.stop();
                    println!();
                }

                let image_name: String;
                
                if let Ok(filename) = utils::get_filename(image_path) {
                    image_name = filename;
                } else {
                    eprintln!(
                        "{}{}No filename found in the path.{}",
                        color::Fg(color::Red),
                        style::Bold,
                        style::Reset
                    );
                    process::exit(1);
                }
            
                let mut image_data = ImageData{
                    name: image_name, 
                    uri: (image_path.to_string()), 
                    colors: Vec::new(),
                    is_name,
                    is_hex,
                    is_rgb,
                    is_hsl,
                    is_lab,
                };
                
            for (color, _) in result.iter() {
                let mut color_data = ColorData::new();
                let rgb = RGB::from(color);

                if is_hex{
                    color_data.hex = Some(rgb.hex());
                }
                if is_rgb{
                    color_data.set_rgb(&rgb);
                }
                if is_hsl{
                    color_data.set_hsl(&HSL::from(color));
                }
                if is_lab{
                    color_data.set_lab(&color)
                }
                if is_name {
                    color_data.set_name(utils::near_color_name(color));
                }
                image_data.colors.push(color_data);
            }
            images_data.images_data.push(image_data);
            
            if !is_quiet{
                println!(
                    "{}{}✓ Success!{} Took {}ms",
                    color::Fg(color::Green),
                    style::Bold,
                    style::Reset,
                    time
                );
            }
        }
        
        // Generates an HTML file. Uses Minijinja for HTML rendering.
        if let Err(err) = utils::generate_html(images_data) {
            eprintln!(
                "{}{}Error generating HTML file.{} {}",
                color::Fg(color::Red),
                style::Bold,
                style::Reset,
                err
            );
            process::exit(1);
        } 
        return;
    }

    // Enumerate through each image_path and generate palettes
    for (i, image_path) in image_paths.enumerate() {

        if is_quiet {
            // Quiet mode only shows the result separated by ':'

            let (result, _) = pigmnts(image_path, counts[i])
                .unwrap_or_else(|err| {
                    eprintln!("Problem creating palette: {}", err);
                    process::exit(1);
                });

            for (color, dominance) in result.iter() {
                let rgb = RGB::from(color);

                let record = conditional_vec![
                    is_hex => || rgb.hex(),
                    is_rgb => || rgb,
                    is_hsl => || HSL::from(color),
                    is_lab => || color,
                    is_dom => || dominance * 100.0,
                    is_name => || utils::near_color_name(color)
                ];

                println!("{}", record.join(":"));
            }

        } else {

            print!("{}{}Creating a palette of ", color::Fg(color::White), style::Bold);
            print!("{}{} ", color::Fg(color::Blue), counts[i]);
            print!("{}colors from ", color::Fg(color::White));
            println!("{}{}{}", color::Fg(color::Blue), image_path, style::Reset);

            // Show the spinner in the terminal
            let sp = Spinner::new(Spinners::Dots, String::default());
            let (result, time) = pigmnts(image_path, counts[i])
                .unwrap_or_else(|e| {
                    eprintln!(
                        "{}{}Problem creating palette:{} {}",
                        color::Fg(color::Red),
                        style::Bold,
                        style::Reset,
                        e
                    );
                    process::exit(1);
                });

            // Stop the spinner
            sp.stop();
            println!();

            let mut table = Table::new();
            table.set_format(
                format::FormatBuilder::from(*format::consts::FORMAT_CLEAN)
                    .padding(2, 2)
                    .build()
            );
            let titles = conditional_vec![
                true => || "",  // Title for color preview
                is_name => || "Name",
                is_hex => || "Hex",
                is_rgb => || "RGB",
                is_hsl => || "HSL",
                is_lab => || "LAB",
                is_dom => || "Dominance"
            ];
            table.set_titles(
                Row::new(
                    titles
                        .iter()
                        .map(|x| cell!(bcFw -> x))
                        .collect()
                )
            );

            for (color, dominance) in result.iter() {
                let rgb = RGB::from(color);
                let mut record = row![
                    // Color preview is added
                    format!("{}  {}", color::Bg(color::Rgb(rgb.r, rgb.g, rgb.b)), style::Reset)
                ];

                let values = conditional_vec![
                    is_name => || utils::near_color_name(color),
                    is_hex => || rgb.hex(),
                    is_rgb => || rgb,
                    is_hsl => || HSL::from(color),
                    is_lab => || color,
                    is_dom => || format!("{}%", dominance * 100.0)
                ];

                for value in values.iter() {
                    record.add_cell(cell!(value));
                }

                table.add_row(record);
            }
            table.printstd();
            println!();

            println!(
                "{}{}✓ Success!{} Took {}ms",
                color::Fg(color::Green),
                style::Bold,
                style::Reset,
                time
            );
        }
    }
}