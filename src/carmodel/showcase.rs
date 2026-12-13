//! What the car screen says about each car: a line of character and a few plain facts about the model.
//!
//! Every car drives on the same physics, so nothing here rates one above
//! another: the facts describe the shape the model draws, not how it
//! handles. A new [`Car`] does not compile until it has an entry.

use super::Car;

/// The car screen's words for one car. Its name is the model's `title`.
#[derive(Clone, Copy, Debug)]
pub struct Showcase {
    /// One line under the name.
    pub tagline: &'static str,
    /// A few `LABEL`, `value` pairs, shown side by side.
    pub facts: &'static [(&'static str, &'static str)],
}

impl Car {
    pub fn showcase(self) -> Showcase {
        match self {
            Car::Buggy => Showcase {
                tagline: "tubes, travel and not much else - built to fly the rough stuff",
                facts: &[
                    ("BODY", "open tube frame, one seat"),
                    ("ENGINE", "behind the driver"),
                    ("SUSPENSION", "long-travel arms"),
                ],
            },
            Car::Stratos => Showcase {
                tagline: "a wedge-shaped rally legend, short, wide and made for gravel",
                facts: &[
                    ("BODY", "two-seat wedge coupe"),
                    ("ENGINE", "mid-mounted"),
                    ("SUSPENSION", "struts all round"),
                ],
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_car_has_something_to_say() {
        for car in Car::ALL {
            let showcase = car.showcase();
            assert!(!showcase.tagline.is_empty());
            assert!(!showcase.facts.is_empty() && showcase.facts.len() <= 4);
            for (label, value) in showcase.facts {
                assert_eq!(*label, label.to_uppercase());
                assert!(!value.is_empty());
            }
        }
    }
}
