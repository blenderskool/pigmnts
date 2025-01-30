use pigmnts::color::{LAB, RGB};
use std::collections::HashMap;
use lazy_static::lazy_static;
use minijinja::{Environment,Value, context};
use std::fs::File;
use std::path::Path;

use crate::ImagesData;

/// Coverts a hex string to RGB color
fn hex_to_rgb(s: &str) -> RGB {
  let hex = s.replace("#", "").to_lowercase();

  let hex_num = usize::from_str_radix(&hex, 16).unwrap();
  return RGB {
      r: (hex_num >> 16) as u8,
      g: ((hex_num >> 8) & 0x00FF) as u8,
      b: (hex_num & 0x0000_00FF) as u8,
  };
}

lazy_static! {
  static ref COLOR_NAMES: (Vec<String>, Vec<LAB>) = {
      let data: HashMap<String, String> = serde_cbor::from_slice(
        include_bytes!(
          concat!(env!("OUT_DIR"), "/colornames.cbor"))
      ).unwrap();

      let values: Vec<LAB> = data
          .iter()
          .map(|(val, _)| LAB::from(&hex_to_rgb(val)))
          .collect();

      return (data.values().cloned().collect(), values);
  };
}

/// Returns nearest name of a color
pub fn near_color_name(color: &LAB) -> &String {
  return &COLOR_NAMES.0[color.nearest(&COLOR_NAMES.1).0];
}

static PIGMNTS_TEMPLATE: &str = r#"<!DOCTYPE html>
<html lang="en">
<head>
    <meta charset="UTF-8">
    <meta name="viewport" content="width=device-width, initial-scale=1.0">
    <title>Pigmnts</title>
    <style>
        body {
            font-family: Arial, sans-serif;
            margin: 0;
            padding: 0;
            display: flex;
            justify-content: center;
            align-items: center;
            min-height: 100vh;
            background-color: #f9f9f9;
        }
        .content-container {
            width: 50%;
            background-color: #fff;
            box-shadow: 0 4px 8px rgba(0, 0, 0, 0.1);
            border-radius: 8px;
            padding: 20px;
        }
        .item-container {
            display: flex;
            flex-direction: row;
            justify-content: space-between;
            align-items: flex-start;
            border-bottom: 1px solid #ddd;
            padding: 10px 0;
        }
        .image {
            flex: 1;
            align-self: center;
            width: 150px;
            height: 150px;
            margin-right: 20px;
        }
        .image-title {
            text-align: center;
            font-weight: bold;
            margin-bottom: 8px;
        }
        .image img {
            max-width: 100%;
            max-height: 150px;
            object-fit: contain;
            border: 1px solid #ccc;
        }
        .palette-table-container {
            flex: 3;
            overflow-y: auto;
            max-height: 200px;
        }
        .palette-table {
            width: 100%;
            border-collapse: collapse;
            border: 1px solid #ddd;
        }
        .palette-table th, .palette-table td {
            border: 1px solid #ddd;
            padding: 8px;
            text-align: center;
        }
        .palette-table th {
            background-color: #f3f3f3;
            font-weight: bold;
            font-size: 15px;
        }

        .palette-table td {
            font-size: 12px;
        }
        .palette-table td .color-block {
            width: 40px;
            height: 20px;
            align-self: center;
            display: inline-block;
        }
    </style>
</head>
<body>
    <div class="content-container">
        {% for image_data in images_data.images_data %}
        <div class="item-container">
            <!-- Image -->
            <div class="image">
                <div class="image-title">{{ image_data.name }}</div>
                <img src="{{ image_data.uri }}" alt="Image">
            </div>

            <!-- Color Table -->
            <div class="palette-table-container">
                <table class="palette-table">
                    <thead>
                        <tr>
                            <th>Color</th>
                            {% if image_data.is_name%}
                            <th>Name</th>
                            {% endif %}
                            {% if image_data.is_hex%}
                            <th>Hex</th>
                            {% endif %}
                            {% if image_data.is_rgb%}
                            <th>RGB</th>
                            {% endif %}
                            {% if image_data.is_hsl%}
                            <th>HSL</th>
                            {% endif %}
                            {% if image_data.is_lab%}
                            <th>L'AB</th>
                            {% endif %}
                        </tr>
                    </thead>
                    <tbody>
                        {% for color_data in image_data.colors %}
                        <tr>
                            <td><span class="color-block" style="background-color: {{ color_data.hex }};"></span></td>
                            
                            {% if image_data.is_name%}
                            <td>{{ color_data.name }}</td>
                            {% endif %}

                            {% if image_data.is_hex%}
                            <td>{{ color_data.hex }}</td>
                            {% endif %}

                            {% if image_data.is_rgb%}
                            <td>{{ color_data.rgb }}</td>
                            {% endif %}

                            {% if image_data.is_hsl%}
                            <td>{{ color_data.hsl }}</td>
                            {% endif %}
                            
                            {% if image_data.is_lab%}
                            <td>{{ color_data.lab }}</td>
                            {% endif %}
                        </tr>
                        {% endfor %}
                    </tbody>
                </table>
            </div>
        </div>
        {% endfor %}
    </div>
</body>
</html>"#;

/// Generates HTML file using minijinja
pub fn generate_html(data: ImagesData) -> Result<(), Box<dyn std::error::Error>> {
  let mut env = Environment::empty();

  env.add_template("pigmnts_template", PIGMNTS_TEMPLATE)
      .map_err(|err| {
          eprintln!("Failed to add template: {}", err);
          err
      })?;

  let template = env.get_template("pigmnts_template").map_err(|err| {
      eprintln!("Failed to get template: {}", err);
      err
  })?;

  let ctx = context!(images_data => Value::from_serialize(data));

  let buffer = File::create("pigmnts.html").map_err(|err| {
      eprintln!("Failed to create output file: {}", err);
      err
  })?;

  template
      .render_to_write(ctx, buffer)
      .map_err(|err| {
          eprintln!("Failed to render template: {}", err);
          err
      })?;

  Ok(())
}

/// Extracts filename in an OS-independent way from the given path
pub fn get_filename(image_path: &str) -> Result<String, String>{
  let path = Path::new(image_path);
  if let Some(filename) = path.file_name() {
      let filename = filename.to_string_lossy();
      Ok(filename.to_string())
  } else {
      Err("No filename found in the given path.".to_string())
  }
}
