//! How do Mac apps expose their controls? One block of answers per question.
//!
//! It prints roles, counts, codes and times, and for question 8 the names of
//! macOS's own programs. Never a control's name or value, or a window title.
//! It presses only what is in windows it opened itself.
use std::collections::{BTreeMap, BTreeSet, HashSet};

#[cfg(target_os = "macos")]
mod form;
#[cfg(target_os = "macos")]
mod native;
#[cfg(target_os = "macos")]
mod questions;
#[cfg(target_os = "macos")]
pub use questions::run;

/// One question for a real Mac.
struct Question {
    number: u8,
    title: &'static str,
    /// What the person has to do, said before it starts.
    todo: &'static str,
    /// Cannot be answered while nobody is at the Mac.
    person: bool,
    /// It ends after this long, answered or not.
    seconds: u64,
}

const OPEN_APPS: &str = "Have these open before you start: TextEdit with a new empty document, \
a Finder window, System Settings, and Chrome with any web page. An app that is not open is skipped.";
const HANDS_OFF: &str = "Nothing to do. The probe opens a small window of its own and closes it \
again. Please leave the mouse and keyboard alone until it is gone.";

const QUESTIONS: [Question; 9] = [
    Question {
        number: 1,
        title: "Are both permissions there?",
        todo: "Nothing to do.",
        person: false,
        seconds: 5,
    },
    Question {
        number: 2,
        title: "How long does it take to read a window?",
        todo: OPEN_APPS,
        person: false,
        seconds: 60,
    },
    Question {
        number: 3,
        title: "How soon after its start does an app show its page?",
        todo: "You restart two apps. The probe says when.",
        person: true,
        seconds: 300,
    },
    Question {
        number: 4,
        title: "Does a control keep its hash from one read to the next?",
        todo: OPEN_APPS,
        person: false,
        seconds: 60,
    },
    Question {
        number: 5,
        title: "Can an open Save panel be read?",
        todo: HANDS_OFF,
        person: false,
        seconds: 40,
    },
    Question {
        number: 6,
        title: "Where does an open menu appear?",
        todo: HANDS_OFF,
        person: false,
        seconds: 75,
    },
    Question {
        number: 7,
        title: "What does a press that opens an alert return?",
        todo: HANDS_OFF,
        person: false,
        seconds: 45,
    },
    Question {
        number: 8,
        title: "Which programs show system prompts and the lock screen?",
        todo: "You answer two prompts and lock the screen. The probe says when.",
        person: true,
        seconds: 150,
    },
    Question {
        number: 9,
        title: "Does a look at a point pass through a click-through window?",
        todo: HANDS_OFF,
        person: false,
        seconds: 40,
    },
];

/// What to ask in this run.
struct Plan {
    questions: BTreeSet<u8>,
    unattended: bool,
}

impl Plan {
    /// Numbers pick questions, none means all. `--unattended` leaves out what
    /// needs a person.
    fn parse(arguments: &[String]) -> Result<Self, String> {
        let mut plan = Self {
            questions: BTreeSet::new(),
            unattended: false,
        };
        for argument in arguments {
            if argument == "--unattended" {
                plan.unattended = true;
                continue;
            }
            let known = QUESTIONS
                .iter()
                .find(|question| question.number.to_string() == *argument)
                .ok_or_else(|| {
                    format!(
                        "usage: controls [--unattended] [1 to {}]...",
                        QUESTIONS.len()
                    )
                })?;
            plan.questions.insert(known.number);
        }
        if plan.questions.is_empty() {
            plan.questions = QUESTIONS.iter().map(|question| question.number).collect();
        }
        if plan.unattended {
            for question in QUESTIONS.iter().filter(|question| question.person) {
                plan.questions.remove(&question.number);
            }
        }
        Ok(plan)
    }
}

/// An app chooses its role names, so only what looks like one is printed.
fn public_role(role: &str) -> &str {
    let named = role.strip_prefix("AX").is_some_and(|name| {
        (1..=40).contains(&name.len()) && name.bytes().all(|byte| byte.is_ascii_alphanumeric())
    });
    if named {
        role
    } else {
        "(other)"
    }
}

/// The name of a program that is part of macOS. What else runs on this Mac is
/// nobody's business, so any other path gives `None`.
fn system_program(path: &str) -> Option<&str> {
    const PLACES: [&str; 5] = [
        "/System/Library/",
        "/System/Applications/",
        "/usr/libexec/",
        "/usr/bin/",
        "/usr/sbin/",
    ];
    if path.contains("/../") || !PLACES.iter().any(|place| path.starts_with(place)) {
        return None;
    }
    path.rsplit('/').next().filter(|name| !name.is_empty())
}

/// The app folder, if this is the path of an app's main program and not of a
/// helper inside it.
fn app_folder(path: &str) -> Option<&str> {
    let (folder, program) = path.split_once(".app/Contents/MacOS/")?;
    let outer = !folder.contains(".app/") && !program.contains('/');
    outer.then(|| path.get(..folder.len() + ".app".len()))?
}

/// A window as the window list gives it.
struct Listed {
    /// x, y, width and height in points.
    frame: [f64; 4],
    title: String,
}

/// What the app's rule for window ids says (`windows_list.rs::identify`).
#[derive(Debug, PartialEq)]
enum Match {
    ByFrame,
    ByTitle,
    /// So many share the frame, and the title does not decide.
    Unclear(usize),
    NoneThere,
}

fn same_frame(a: [f64; 4], b: [f64; 4]) -> bool {
    a.iter().zip(b).all(|(a, b)| (a - b).abs() <= 1.0)
}

fn identify(windows: &[Listed], frame: [f64; 4], title: Option<&str>) -> Match {
    let same: Vec<_> = windows
        .iter()
        .filter(|window| same_frame(window.frame, frame))
        .collect();
    match same.len() {
        0 => Match::NoneThere,
        1 => Match::ByFrame,
        several => {
            let titled = title.filter(|title| !title.is_empty()).map_or(0, |title| {
                same.iter().filter(|window| window.title == title).count()
            });
            if titled == 1 {
                Match::ByTitle
            } else {
                Match::Unclear(several)
            }
        }
    }
}

/// One control of a read.
struct Seen {
    /// Which child of which child, from the top.
    place: Vec<u32>,
    role: String,
    hash: usize,
}

/// The same places in two reads.
#[derive(Debug, PartialEq)]
struct Compared {
    /// Same place and role in both reads.
    matched: usize,
    /// Of these, how many have the same hash.
    same_hash: usize,
}

fn compare(first: &[Seen], second: &[Seen]) -> Compared {
    let before: BTreeMap<_, _> = first
        .iter()
        .map(|seen| ((&seen.place, &seen.role), seen.hash))
        .collect();
    let pairs: Vec<_> = second
        .iter()
        .filter_map(|seen| Some((seen.hash, *before.get(&(&seen.place, &seen.role))?)))
        .collect();
    Compared {
        matched: pairs.len(),
        same_hash: pairs.iter().filter(|(now, then)| now == then).count(),
    }
}

/// How many controls of one read have a hash that an earlier one has too.
fn shared_hashes(read: &[Seen]) -> usize {
    let hashes: HashSet<_> = read.iter().map(|seen| seen.hash).collect();
    read.len() - hashes.len()
}

/// One read of an app that wakes up.
struct WakeRead {
    /// When it ended, counted from the app's first window.
    ms: u128,
    count: usize,
    /// Whether a web page with something in it was there.
    page: bool,
}

/// When the page was there for the first time.
fn page_after(reads: &[WakeRead]) -> Option<u128> {
    reads.iter().find(|read| read.page).map(|read| read.ms)
}

/// Whether the last reads all had the page and the same number of controls. A
/// page grows for a while after it is first there.
fn settled(reads: &[WakeRead]) -> bool {
    /// Four reads are three pauses of 250 ms.
    const SAME: usize = 4;
    reads.last().is_some_and(|last| {
        reads.len() >= SAME
            && reads
                .iter()
                .rev()
                .take(SAME)
                .all(|read| read.page && read.count == last.count)
    })
}

/// What to print for a part of question 8 that showed nothing. Only a request that
/// came back at once proves that there was no prompt: one that still runs, or a
/// locked screen, may have shown something the probe cannot see.
fn nothing_seen(answered_at_once: bool) -> &'static str {
    if answered_at_once {
        "no prompt was shown, not answered"
    } else {
        "nothing new was seen"
    }
}

/// Whether a run that nobody watches has to fail: it was allowed to ask, and not
/// one question got an answer. Question 1 is not counted.
fn learned_nothing(unattended: bool, trusted: bool, asked: usize, answered: usize) -> bool {
    unattended && trusted && asked > 0 && answered == 0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plan(arguments: &[&str]) -> Result<Plan, String> {
        let arguments: Vec<_> = arguments.iter().map(|a| (*a).to_owned()).collect();
        Plan::parse(&arguments)
    }

    #[test]
    fn no_numbers_means_every_question() {
        let all = plan(&[]).unwrap();
        assert_eq!(all.questions.len(), QUESTIONS.len());
        assert!(!all.unattended);
        let some = plan(&["8", "3", "3"]).unwrap();
        assert_eq!(some.questions.iter().copied().collect::<Vec<_>>(), [3, 8]);
    }

    #[test]
    fn unattended_leaves_out_what_needs_a_person() {
        let plan = plan(&["--unattended"]).unwrap();
        assert!(plan.unattended);
        assert!(!plan.questions.contains(&3) && !plan.questions.contains(&8));
        assert!(plan.questions.contains(&2));
    }

    #[test]
    fn an_unknown_question_is_refused() {
        for odd in ["0", "10", "x", "--all"] {
            assert!(plan(&[odd]).is_err(), "{odd}");
        }
    }

    #[test]
    fn questions_are_numbered_in_order_and_have_a_limit() {
        for (index, question) in QUESTIONS.iter().enumerate() {
            assert_eq!(usize::from(question.number), index + 1);
            assert!(question.seconds > 0);
        }
    }

    #[test]
    fn only_role_names_are_printed() {
        assert_eq!(public_role("AXButton"), "AXButton");
        for odd in [
            "",
            "AX",
            "Ann's file",
            "AXAnn's file",
            "AX\u{1b}[2J",
            "Button",
        ] {
            assert_eq!(public_role(odd), "(other)", "{odd}");
        }
        assert_eq!(public_role(&format!("AX{}", "a".repeat(60))), "(other)");
    }

    #[test]
    fn only_programs_of_macos_are_named() {
        let named = |path| system_program(path);
        assert_eq!(
            named("/System/Library/Frameworks/Security.framework/Versions/A/MachServices/SecurityAgent.bundle/Contents/MacOS/SecurityAgent"),
            Some("SecurityAgent")
        );
        assert_eq!(named("/usr/libexec/coreauthd"), Some("coreauthd"));
        for private in [
            "/Applications/Ann.app/Contents/MacOS/Ann",
            "/Users/ann/tool",
            "/usr/local/bin/tool",
            "/System/../Users/ann/tool",
            "/System/Volumes/Data/Users/ann/tool",
            "/System/Volumes/Data/Applications/Ann.app/Contents/MacOS/Ann",
            "",
        ] {
            assert_eq!(named(private), None, "{private}");
        }
    }

    #[test]
    fn an_electron_app_is_its_main_program_only() {
        assert_eq!(
            app_folder("/Applications/Code.app/Contents/MacOS/Electron"),
            Some("/Applications/Code.app")
        );
        for other in [
            "/Applications/Code.app/Contents/Frameworks/Code Helper.app/Contents/MacOS/Code Helper",
            "/usr/bin/true",
        ] {
            assert_eq!(app_folder(other), None, "{other}");
        }
    }

    #[test]
    fn a_window_is_found_by_frame_then_title() {
        let at = |x, title| Listed {
            frame: [x, 0.0, 100.0, 50.0],
            title: String::from(title),
        };
        let find = |windows: &[Listed], x, title| identify(windows, [x, 0.0, 100.0, 50.0], title);
        let apart = [at(0.0, ""), at(30.0, "")];
        assert_eq!(find(&apart, 30.5, None), Match::ByFrame);
        assert_eq!(find(&apart, 60.0, None), Match::NoneThere);
        let stacked = [at(0.0, "One"), at(0.0, "Two")];
        assert_eq!(find(&stacked, 0.0, Some("Two")), Match::ByTitle);
        assert_eq!(find(&stacked, 0.0, Some("Three")), Match::Unclear(2));
        assert_eq!(find(&stacked, 0.0, None), Match::Unclear(2));
    }

    #[test]
    fn two_reads_are_compared_control_by_control() {
        let one = |place: &[u32], hash| Seen {
            place: place.to_vec(),
            role: "AXButton".into(),
            hash,
        };
        let first = [one(&[0], 1), one(&[0, 1], 2), one(&[0, 2], 2)];
        let second = [one(&[0], 1), one(&[0, 1], 9), one(&[0, 3], 2)];
        let compared = compare(&first, &second);
        assert_eq!(
            compared,
            Compared {
                matched: 2,
                same_hash: 1
            }
        );
        assert_eq!(shared_hashes(&first), 1);
    }

    fn wake(reads: &[(usize, bool)]) -> Vec<WakeRead> {
        (0..)
            .zip(reads)
            .map(|(n, &(count, page))| WakeRead {
                ms: n * 250,
                count,
                page,
            })
            .collect()
    }

    #[test]
    fn a_page_is_there_from_the_first_read_that_has_it() {
        let reads = wake(&[(3, false), (3, false), (90, true), (95, true)]);
        assert_eq!(page_after(&reads), Some(500));
        assert_eq!(page_after(&wake(&[(3, false)])), None);
    }

    #[test]
    fn a_page_has_settled_once_its_count_stays() {
        let (asleep, page) = ((3, false), (90, true));
        assert!(!settled(&wake(&[asleep; 6])), "asleep, not settled");
        assert!(!settled(&wake(&[page; 3])), "too few reads");
        assert!(!settled(&wake(&[page, page, page, (91, true)])));
        assert!(!settled(&wake(&[(90, false), page, page, page])));
        assert!(settled(&wake(&[asleep, page, page, page, page])));
    }

    #[test]
    fn a_prompt_counts_as_not_shown_only_when_macos_answered_by_itself() {
        assert_eq!(nothing_seen(true), "no prompt was shown, not answered");
        assert_eq!(nothing_seen(false), "nothing new was seen");
    }

    #[test]
    fn a_run_without_a_person_fails_only_when_it_learned_nothing() {
        assert!(learned_nothing(true, true, 5, 0));
        assert!(!learned_nothing(true, true, 5, 1));
        assert!(!learned_nothing(true, true, 0, 0), "only question 1 asked");
        assert!(!learned_nothing(true, false, 5, 0), "no permission");
        assert!(!learned_nothing(false, true, 5, 0), "a person reads it");
    }
}
