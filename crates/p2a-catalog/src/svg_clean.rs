/// Strips the decorative `#879196` outer border rect from AWS 90x90 category icons
/// and crops the viewBox to `5 5 80 80` so category tiles are full-bleed like service icons.
pub fn clean_category_svg(content: &[u8]) -> Vec<u8> {
    let Ok(text) = std::str::from_utf8(content) else {
        return content.to_vec();
    };

    let without_border = strip_stroke_rect(text, "#879196");
    if without_border == text {
        return content.to_vec();
    }

    let cropped = without_border
        .replace(r#"viewBox="0 0 90 90""#, r#"viewBox="5 5 80 80""#)
        .replace(
            r#"width="90px" height="90px""#,
            r#"width="80px" height="80px""#,
        );

    cropped.into_bytes()
}

fn strip_stroke_rect(svg: &str, stroke_color: &str) -> String {
    let mut output = String::with_capacity(svg.len());
    let mut rest = svg;

    while let Some(rect_start) = rest.find("<rect") {
        output.push_str(&rest[..rect_start]);
        let after_start = &rest[rect_start..];

        let Some(tag_end_rel) = after_start.find('>') else {
            output.push_str(after_start);
            return output;
        };

        let open_tag = &after_start[..=tag_end_rel];
        let is_self_closing = open_tag.ends_with("/>");
        let needle = format!(r#"stroke="{stroke_color}""#);

        if open_tag.contains(&needle) {
            if is_self_closing {
                rest = &after_start[tag_end_rel + 1..];
                continue;
            }
            if let Some(close_rel) = after_start[tag_end_rel + 1..].find("</rect>") {
                rest = &after_start[tag_end_rel + 1 + close_rel + "</rect>".len()..];
                continue;
            }
        }

        output.push_str(open_tag);
        rest = &after_start[tag_end_rel + 1..];
    }

    output.push_str(rest);
    output
}
