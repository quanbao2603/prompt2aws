/// AWS ships category icons as 90x90 SVGs: an 80x80 colored tile inset at (5, 5)
/// plus a decorative 2px `#879196` border `<rect>`. This strips that border rect and
/// crops the viewBox to `5 5 80 80` so category icons align with service/resource tiles.
pub fn clean_category_svg(raw: &[u8]) -> Vec<u8> {
    let Ok(text) = std::str::from_utf8(raw) else {
        return raw.to_vec();
    };

    let Some(stripped) = strip_border_rect(text) else {
        return raw.to_vec();
    };

    let cropped = stripped
        .replacen("viewBox=\"0 0 90 90\"", "viewBox=\"5 5 80 80\"", 1)
        .replacen(
            "width=\"90px\" height=\"90px\"",
            "width=\"80px\" height=\"80px\"",
            1,
        );

    cropped.into_bytes()
}

fn strip_border_rect(svg: &str) -> Option<String> {
    let mut output = String::with_capacity(svg.len());
    let mut rest = svg;
    let mut removed_any = false;

    while let Some(start) = rest.find("<rect") {
        output.push_str(&rest[..start]);
        let after_start = &rest[start..];

        let Some(tag_end_rel) = after_start.find('>') else {
            output.push_str(after_start);
            return if removed_any { Some(output) } else { None };
        };

        let open_tag = &after_start[..=tag_end_rel];
        let is_self_closing = open_tag.ends_with("/>");

        let (full_elem_len, is_border) = if is_self_closing {
            (tag_end_rel + 1, open_tag.contains("stroke=\"#879196\""))
        } else if let Some(close_rel) = after_start[tag_end_rel + 1..].find("</rect>") {
            let end = tag_end_rel + 1 + close_rel + "</rect>".len();
            (end, open_tag.contains("stroke=\"#879196\""))
        } else {
            (tag_end_rel + 1, false)
        };

        if is_border {
            removed_any = true;
        } else {
            output.push_str(&after_start[..full_elem_len]);
        }

        rest = &after_start[full_elem_len..];
    }

    output.push_str(rest);
    if removed_any {
        Some(output)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::clean_category_svg;

    #[test]
    fn strips_aws_category_border_and_crops_viewbox() {
        let input = r##"<svg width="90px" height="90px" viewBox="0 0 90 90"><rect stroke="#879196" x="1" y="1" width="88" height="88"/><rect fill="#ED7100" x="5" y="5" width="80" height="80"/></svg>"##;
        let out_bytes = clean_category_svg(input.as_bytes());
        let out = std::str::from_utf8(&out_bytes).unwrap_or("");
        assert!(!out.contains("#879196"));
        assert!(out.contains("viewBox=\"5 5 80 80\""));
        assert!(out.contains("width=\"80px\" height=\"80px\""));
        assert!(out.contains("#ED7100"));
    }
}
