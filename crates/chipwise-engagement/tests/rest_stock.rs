use chipwise_engagement::{
    Bounds, EngagementModel, Move, Settings, Shape, Tool, swept_stock::StockColumns,
};

/// A bored round blank supplied by a previous process.
struct Sleeve;
impl StockColumns for Sleeve {
    fn bounds(&self) -> Bounds {
        Bounds {
            min: [-4.0, -4.0, -8.0],
            max: [4.0, 4.0, 0.0],
        }
    }

    fn intervals_into(&self, x: f64, y: f64, low: f64, high: f64, out: &mut Vec<[f64; 2]>) {
        out.clear();
        let lo = low.max(-8.0);
        let hi = high.min(0.0);
        if (2.0..=4.0).contains(&x.hypot(y)) && lo < hi {
            out.push([lo, hi]);
        }
    }
}

#[test]
fn custom_initial_solid_can_be_machined_and_queried_as_rest_stock() {
    let plunge = Move {
        from: [0.0, 0.0, 1.0],
        to: [0.0, 0.0, -5.0],
        dir: 1,
        rapid: false,
        tool: Some(Tool {
            radius: 4.0,
            flute_length: 8.0,
            shape: Shape::Flat,
        }),
    };
    let model =
        EngagementModel::from_columns(Sleeve, vec![plunge, plunge], Settings::default()).unwrap();
    let first = model.sample(0, 0.5).unwrap();
    assert!((first.end_contact_fraction.unwrap() - 0.75).abs() < 0.001);
    assert!((first.swept_area_mm2.unwrap() - 12.0 * std::f64::consts::PI).abs() < 0.001);
    assert_eq!(model.sample(1, 0.5).unwrap().swept_area_mm2, Some(0.0));
    assert_eq!(
        model.stock().intervals(3.0, 0.0, 2, 0.0, -8.0, 0.0),
        vec![[-8.0, -5.0]]
    );
}

#[test]
fn axial_rapid_detects_material_at_the_rim_and_at_the_axis() {
    let rapid = Move {
        from: [0.0, 0.0, -4.0],
        to: [0.0, 0.0, -2.0],
        dir: 1,
        rapid: true,
        tool: Some(Tool {
            radius: 4.0,
            flute_length: 8.0,
            shape: Shape::Flat,
        }),
    };
    for (stock, expected) in [
        (
            Bounds {
                min: [3.98, -8.0, -8.0],
                max: [8.0, 8.0, 0.0],
            },
            true,
        ),
        (
            Bounds {
                min: [-0.01, -0.01, -8.0],
                max: [0.01, 0.01, 0.0],
            },
            true,
        ),
        (
            Bounds {
                min: [4.0, -8.0, -8.0],
                max: [8.0, 8.0, 0.0],
            },
            false,
        ),
    ] {
        let model = EngagementModel::new(vec![stock], vec![rapid], Settings::default()).unwrap();
        let sample = model.sample(0, 0.5).unwrap();
        assert_eq!(sample.rapid_contact, Some(expected));
        assert_eq!(sample.swept_area_mm2, Some(0.0));
    }
}
