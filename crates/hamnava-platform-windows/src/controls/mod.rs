//! Reads and uses app controls through UI Automation.
mod act;
mod point;
mod read;
mod row;
mod web;

use std::time::Duration;

use async_trait::async_trait;
use hamnava_platform::worker::{Failure, Worker};
use hamnava_platform::{
    ActOutcome, ControlKey, ControlNode, ControlSource, ControlTarget, ControlVerb, PlatformError,
    WindowControls,
};

use self::read::{unavailable, Session};

/// How long a caller waits for a read, a wake-up included.
const READ_WAIT: Duration = Duration::from_secs(8);

/// How long a caller waits for one action.
const ACT_WAIT: Duration = Duration::from_secs(3);

/// The controls of other apps' windows.
pub struct WindowsControls {
    worker: Worker<Session>,
}

impl WindowsControls {
    /// Starts nothing yet: the thread comes with the first read.
    pub fn new() -> Self {
        Self {
            worker: Worker::new("controls"),
        }
    }
}

fn read_failure(failure: Failure) -> PlatformError {
    match failure {
        Failure::Refused(error) => error,
        Failure::TimedOut | Failure::Unfinished => {
            unavailable("the app did not show its controls in time")
        }
    }
}

/// A wait that ends before the action prevents it. One that ends during it leaves
/// the result open, and a press then counts as sent, so that nobody presses again.
fn act_result(
    verb: ControlVerb,
    result: Result<ActOutcome, Failure>,
) -> Result<ActOutcome, PlatformError> {
    match result {
        Ok(outcome) => Ok(outcome),
        Err(Failure::Refused(error)) => Err(error),
        Err(Failure::TimedOut) => Err(unavailable(
            "the app did not answer in time; nothing was done",
        )),
        Err(Failure::Unfinished) if verb == ControlVerb::Press => Ok(ActOutcome::Sent),
        Err(Failure::Unfinished) => Err(act::unknown()),
    }
}

#[async_trait]
impl ControlSource for WindowsControls {
    async fn read(&self, window_id: &str) -> Result<WindowControls, PlatformError> {
        let window_id = window_id.to_owned();
        self.worker
            .run(READ_WAIT, move |session, caller| {
                session.read(&window_id, caller)
            })
            .await
            .map_err(read_failure)
    }
    async fn read_part(
        &self,
        window_id: &str,
        key: &ControlKey,
    ) -> Result<WindowControls, PlatformError> {
        let (window_id, key) = (window_id.to_owned(), key.clone());
        self.worker
            .run(READ_WAIT, move |session, _| {
                session.read_part(&window_id, &key)
            })
            .await
            .map_err(read_failure)
    }
    async fn act(
        &self,
        target: &ControlTarget,
        verb: ControlVerb,
        text: Option<&str>,
    ) -> Result<ActOutcome, PlatformError> {
        let (target, text) = (target.clone(), text.map(str::to_owned));
        let result = self
            .worker
            .run(ACT_WAIT, move |session, caller| {
                act::act(session, &target, verb, text.as_deref(), caller)
            })
            .await;
        act_result(verb, result)
    }
    async fn recognise_text(&self, window_id: &str) -> Result<Vec<ControlNode>, PlatformError> {
        crate::text::recognise(window_id).await
    }
    async fn takes_click(&self, window_id: &str, x: i32, y: i32) -> Result<bool, PlatformError> {
        point::takes_click(window_id, x, y).await
    }
    async fn hamnava_takes_click(&self, x: i32, y: i32) -> Result<bool, PlatformError> {
        point::hamnava_takes_click(x, y).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::windows_list::WindowsWindowManager;
    use hamnava_platform::{ControlRole, WindowManager};
    use std::os::windows::process::CommandExt;
    use windows_sys::Win32::{
        System::Threading::CREATE_NO_WINDOW,
        UI::WindowsAndMessaging::{GetSystemMetrics, SM_CXSCREEN, SM_CYSCREEN, SW_SHOWNOACTIVATE},
    };

    /// Counts and times only: nothing of this PC's windows is printed.
    async fn live_read(app: &str) -> (WindowsControls, WindowControls) {
        let window = WindowsWindowManager
            .list()
            .await
            .unwrap()
            .into_iter()
            .find(|window| window.app.eq_ignore_ascii_case(app))
            .expect("open the app before running");
        let source = WindowsControls::new();
        let read = source.read(&window.id).await.unwrap();
        report(app, &read);
        (source, read)
    }

    fn report(app: &str, read: &WindowControls) {
        let usable = |node: &&ControlNode| node.verbs.iter().any(|v| *v != ControlVerb::Focus);
        println!(
            "{app}: {} controls, {} usable, {} values, {} ms, truncated {}",
            read.nodes.len(),
            read.nodes.iter().filter(usable).count(),
            read.nodes.iter().filter(|n| n.value.is_some()).count(),
            read.read_ms,
            read.truncated
        );
    }

    #[tokio::test]
    async fn a_window_that_is_not_there_is_an_error() {
        let source = WindowsControls::new();
        assert!(source.read("0").await.is_err());
        assert!(source.read_part("0", &ControlKey(vec![1])).await.is_err());
    }

    /// A window of our own. Notepad would be simpler, but it opens new windows
    /// as tabs beside the user's documents.
    const FORM: &str = r"
$form = New-Object QuietForm
$form.Text = $env:HAMNAVA_TEST_TITLE
$top = 10
function Add-Control($kind, $name) {
    $control = New-Object ('Windows.Forms.' + $kind)
    $control.AccessibleName = $name
    $control.Top = $script:top
    $script:top += 30
    $form.Controls.Add($control)
    $control
}
[void](Add-Control 'TextBox' 'Note')
$fixed = Add-Control 'TextBox' 'Fixed'
$fixed.ReadOnly = $true
$secret = Add-Control 'TextBox' 'Secret'
$secret.UseSystemPasswordChar = $true
$secret.Text = 'not for reading'
$box = Add-Control 'CheckBox' 'Box'
$rows = Add-Control 'ListBox' 'Rows'
$rows.Height = 60
$script:top += 30
[void]$rows.Items.Add('Row')
$off = Add-Control 'Button' 'Off'
$off.Enabled = $false
$tree = Add-Control 'TreeView' 'Tree'
$tree.Height = 55
$script:top += 30
[void]$tree.Nodes.Add('Branch').Nodes.Add('Leaf')
$tabs = Add-Control 'TabControl' 'Tabs'
$tabs.Height = 55
$script:top += 30
$tabs.TabPages.Add('First')
$tabs.TabPages.Add('Second')
$count = Add-Control 'TextBox' 'Count'
$count.Text = '0'
$ask = Add-Control 'Button' 'Ask'
$ask.Add_Click({
    $count.Text = [string](1 + [int]$count.Text)
    # The press does not return until this is closed, as with a message box.
    $question = New-Object QuietForm
    $question.Text = $env:HAMNAVA_TEST_TITLE + ' question'
    $question.Height = 100
    $question.Show($form)
    while ($question.Visible) {
        [Windows.Forms.Application]::DoEvents()
        Start-Sleep -Milliseconds 20
    }
})
$form.Height = 560
$tools = New-Object QuietForm
$tools.Text = 'Tools'
$tools.Height = 100
$inside = New-Object Windows.Forms.Button
$inside.AccessibleName = 'Inside'
$tools.Controls.Add($inside)
$form.Add_Shown({ $tools.Show($form) })
[Windows.Forms.Application]::Run($form)
";

    /// Ends only the process this test started.
    pub(super) struct OwnWindow(pub(super) std::process::Child);
    impl Drop for OwnWindow {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }

    fn own_title() -> String {
        format!("Hamnava controls test {}", std::process::id())
    }

    async fn own_window() -> (OwnWindow, String) {
        open_window(FORM, &own_title()).await
    }

    /// Comes before every script. People work on the PC while these tests run, so
    /// a window of a test is a `QuietForm`: it opens in the corner of the screen,
    /// and neither showing nor clicking it takes the focus. It has to be shown
    /// with `Application.Run` or `Show`, as `ShowDialog` takes the focus.
    const QUIET: &str = r"
Add-Type -AssemblyName System.Windows.Forms
$quiet = @'
  public static bool InFront;
  protected override bool ShowWithoutActivation { get { return true; } }
  protected override System.Windows.Forms.CreateParams CreateParams { get {
    var made = base.CreateParams; made.ExStyle |= 0x08000000;
    if (InFront) made.ExStyle |= 8; return made; } }
  protected override void OnLoad(System.EventArgs e) { base.OnLoad(e);
    var screen = System.Windows.Forms.Screen.PrimaryScreen.WorkingArea;
    Location = new System.Drawing.Point(screen.Right - Width, screen.Bottom - Height); }
'@
Add-Type -ReferencedAssemblies System.Windows.Forms,System.Drawing -TypeDefinition (
    'public class QuietForm : System.Windows.Forms.Form {' + $quiet + '}')
";

    /// Whether the window the user works in belongs to this process.
    fn has_focus(process: u32) -> bool {
        // SAFETY: no pointers; the handle is only asked for its process.
        let front = unsafe { windows_sys::Win32::UI::WindowsAndMessaging::GetForegroundWindow() };
        read::process_of(front) == process
    }

    /// Runs `script`, which shows a [`QUIET`] window with the title from its
    /// environment. The program itself stays hidden.
    pub(super) async fn open_window(script: &str, title: &str) -> (OwnWindow, String) {
        let child = std::process::Command::new("powershell.exe")
            .args(["-NoProfile", "-STA", "-WindowStyle", "Hidden", "-Command"])
            .arg(format!("{QUIET}{script}"))
            .env("HAMNAVA_TEST_TITLE", title)
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()
            .unwrap();
        let child = OwnWindow(child);
        for _ in 0..300 {
            let windows = WindowsWindowManager.list().await.unwrap();
            if let Some(window) = windows.into_iter().find(|window| window.title == title) {
                assert!(!has_focus(child.0.id()), "a test window took the focus");
                return (child, window.id);
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        panic!("the test window did not open");
    }

    fn named<'read>(
        read: &'read WindowControls,
        name: &str,
        role: ControlRole,
    ) -> &'read ControlNode {
        read.nodes
            .iter()
            .find(|node| node.name == name && node.role == role)
            .unwrap_or_else(|| panic!("no {role:?} {name}"))
    }

    fn aim(read: &WindowControls, node: &ControlNode) -> ControlTarget {
        ControlTarget {
            window_id: read.window_id.clone(),
            key: node.key.clone(),
            role: node.role,
            name: node.name.clone(),
        }
    }

    #[tokio::test]
    #[ignore = "Opens a small window of its own, without the focus"]
    async fn live_fills_and_uses_its_own_window() {
        let (own, id) = own_window().await;
        let question = format!("{} question", own_title());
        let source = WindowsControls::new();
        let read = source.read(&id).await.unwrap();
        report("own window", &read);
        let edit = |name| named(&read, name, ControlRole::Edit);

        // Reading: no password value, and no Fill where it cannot work.
        let secret = edit("Secret");
        assert!(secret.password && secret.value.is_none());
        assert!(!secret.verbs.contains(&ControlVerb::Fill));
        assert!(!edit("Fixed").verbs.contains(&ControlVerb::Fill));
        assert!(!named(&read, "Off", ControlRole::Button).enabled);
        assert_eq!(edit("Count").value.as_deref(), Some("0"));

        // A window it opened is read with it, once.
        let inside = read.nodes.iter().filter(|node| node.name == "Inside");
        assert_eq!(inside.count(), 1);

        // Acting, each once.
        let note = aim(&read, edit("Note"));
        for text in ["hello", ""] {
            let filled = source.act(&note, ControlVerb::Fill, Some(text)).await;
            assert_eq!(filled.unwrap(), ActOutcome::Confirmed);
        }
        let fixed = source
            .act(&aim(&read, edit("Fixed")), ControlVerb::Fill, Some("x"))
            .await;
        assert_eq!(fixed.unwrap(), ActOutcome::Unsupported);
        let secret = aim(&read, secret);
        assert!(source
            .act(&secret, ControlVerb::Fill, Some("x"))
            .await
            .is_err());
        let off = aim(&read, named(&read, "Off", ControlRole::Button));
        assert!(source.act(&off, ControlVerb::Press, None).await.is_err());
        let renamed = ControlTarget {
            name: "Other".into(),
            ..note.clone()
        };
        assert!(source
            .act(&renamed, ControlVerb::Fill, Some("x"))
            .await
            .is_err());
        for (name, verb) in [
            ("Box", ControlVerb::Toggle),
            ("Tree", ControlVerb::Expand),
            ("Tree", ControlVerb::Collapse),
        ] {
            let control = read
                .nodes
                .iter()
                .find(|node| node.name == name && node.verbs.contains(&verb))
                .unwrap_or_else(|| panic!("no {name} to {verb:?}"));
            let outcome = source.act(&aim(&read, control), verb, None).await;
            assert_eq!(outcome.unwrap(), ActOutcome::Confirmed, "{name}: {verb:?}");
        }
        let rows = named(&read, "Rows", ControlRole::List);
        let part = source.read_part(&id, &rows.key).await.unwrap();
        assert_eq!(part.nodes[0].key, rows.key);
        let row = named(&part, "Row", ControlRole::ListItem);
        assert_eq!(row.key, named(&read, "Row", ControlRole::ListItem).key);

        // A press that opens a dialog and does not return until it is closed.
        let started = std::time::Instant::now();
        let ask = aim(&read, named(&read, "Ask", ControlRole::Button));
        let pressed = source.act(&ask, ControlVerb::Press, None).await;
        println!(
            "press that opens a dialog: {} ms",
            started.elapsed().as_millis()
        );
        assert_eq!(pressed.unwrap(), ActOutcome::Sent);
        // This old kind of app answers no reads until the press has returned.
        close_dialog(own.0.id(), &question).await;
        let mut after = source.read(&id).await;
        for _ in 0..40 {
            if after.is_ok() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
            after = source.read(&id).await;
        }
        let after = after.unwrap();
        report("after the dialog", &after);
        let count = named(&after, "Count", ControlRole::Edit);
        assert_eq!(count.value.as_deref(), Some("1"), "pressed once");
        let ticked = named(&after, "Box", ControlRole::CheckBox).checked;
        assert_eq!(ticked, Some(true));
    }

    #[tokio::test]
    #[ignore = "Takes the focus: run it only while nobody uses the PC"]
    async fn live_focus_goes_to_a_control() {
        let (_own, id) = own_window().await;
        let source = WindowsControls::new();
        let read = source.read(&id).await.unwrap();
        let note = aim(&read, named(&read, "Note", ControlRole::Edit));
        // Windows may keep the focus where the user is, which reads back as sent.
        assert_ne!(
            source.act(&note, ControlVerb::Focus, None).await.unwrap(),
            ActOutcome::Unsupported
        );
    }

    /// Closes the dialog of the process this test started, and nothing else.
    async fn close_dialog(process: u32, title: &str) {
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            GetWindowThreadProcessId, PostMessageW, WM_CLOSE,
        };
        for _ in 0..50 {
            let windows = WindowsWindowManager.list().await.unwrap();
            if let Some(window) = windows.into_iter().find(|window| window.title == title) {
                let window = window.id.parse::<usize>().unwrap() as *mut core::ffi::c_void;
                let mut owner = 0;
                // SAFETY: both APIs validate the handle; owner is writable, and
                // the message carries no pointers.
                let closed = unsafe {
                    GetWindowThreadProcessId(window, &raw mut owner);
                    assert_eq!(owner, process, "a window of another program");
                    PostMessageW(window, WM_CLOSE, 0, 0)
                };
                assert_ne!(closed, 0);
                return;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        panic!("the press opened no dialog");
    }

    /// Rows that stay while they show another item, as recycled ones do. The
    /// text in the first field is the name of the row.
    const RECYCLED: &str = "
$form = New-Object QuietForm
$form.Text = $env:HAMNAVA_TEST_TITLE
$item = New-Object Windows.Forms.TextBox
$item.AccessibleName = 'Item'
$form.Controls.Add($item)
$count = New-Object Windows.Forms.TextBox
$count.AccessibleName = 'Count'
$count.Text = '0'
$count.Top = 30
$form.Controls.Add($count)
$row = New-Object Windows.Forms.Panel
$row.AccessibleRole = 'ListItem'
$row.AccessibleName = 'Anna'
$row.Top = 60
$delete = New-Object Windows.Forms.Button
$delete.AccessibleName = 'Delete'
$delete.Add_Click({ $count.Text = [string](1 + [int]$count.Text) })
$row.Controls.Add($delete)
$form.Controls.Add($row)
$item.Add_TextChanged({ $row.AccessibleName = $item.Text })
[Windows.Forms.Application]::Run($form)
";

    /// Every control says in 'Heard' when its app is told of a change. The first
    /// ones are plain Win32 fields, whose window counts the message `EN_CHANGE`.
    const FIELDS: &str = r#"
Add-Type -ReferencedAssemblies System.Windows.Forms,System.Drawing -TypeDefinition (@'
using System; using System.Collections.Generic; using System.Runtime.InteropServices; using System.Windows.Forms;
public class Fields : Form {
  [DllImport("user32.dll", CharSet=CharSet.Unicode)] static extern IntPtr CreateWindowExW(int ex, string c, string t, int style, int x, int y, int w, int h, IntPtr parent, IntPtr id, IntPtr i, IntPtr p);
  [DllImport("user32.dll")] static extern IntPtr SendMessageW(IntPtr h, int m, IntPtr w, IntPtr l);
  [DllImport("kernel32.dll", CharSet=CharSet.Unicode)] static extern IntPtr LoadLibraryW(string n);
  public TextBox Heard = new TextBox(); int top = 30;
  Dictionary<long,string> names = new Dictionary<long,string>();
  SortedDictionary<string,int> counts = new SortedDictionary<string,int>();
  public Fields() { Heard.AccessibleName = "Heard"; Heard.Width = 250; Controls.Add(Heard); Height = 600; }
  public void Count(string n) { int c; counts.TryGetValue(n, out c); counts[n] = c + 1;
    string t = ""; foreach (var p in counts) t += " " + p.Key + "=" + p.Value; Heard.Text = t + " "; }
  public void Plain(string name, string cls, int style) {
    LoadLibraryW("msftedit.dll");
    CreateWindowExW(0, "STATIC", name, 0x50000000, 0, top, 100, 20, Handle, IntPtr.Zero, IntPtr.Zero, IntPtr.Zero);
    IntPtr h = CreateWindowExW(0, cls, "", 0x50810000 | style, 110, top, 120, 30, Handle, IntPtr.Zero, IntPtr.Zero, IntPtr.Zero);
    if (cls == "RICHEDIT50W") SendMessageW(h, 0x445, IntPtr.Zero, (IntPtr)1);
    names[h.ToInt64()] = name; top += 40; }
  public void List() {
    IntPtr h = CreateWindowExW(0, "LISTBOX", "", 0x50810001, 250, 30, 120, 40, Handle, IntPtr.Zero, IntPtr.Zero, IntPtr.Zero);
    AddString(h, 0x180, IntPtr.Zero, "row"); rows = h.ToInt64(); }
  long rows;
  [DllImport("user32.dll", CharSet=CharSet.Unicode, EntryPoint="SendMessageW")] static extern IntPtr AddString(IntPtr h, int m, IntPtr w, string l);
  public void Own(string name, Control box, bool multi) { if (multi) ((TextBoxBase)box).Multiline = true; box.AccessibleName = name; box.Top = top; box.Height = 30; top += 40;
    box.TextChanged += delegate { Count(name); }; Controls.Add(box); }
  protected override void WndProc(ref Message m) { string n;
    long code = (m.WParam.ToInt64() >> 16) & 0xffff;
    if (m.Msg == 0x111 && (code == 0x300 || code == 5) && names.TryGetValue(m.LParam.ToInt64(), out n)) Count(n);
    if (m.Msg == 0x111 && code == 1 && m.LParam.ToInt64() == rows) Count("row");
    base.WndProc(ref m); }
  QUIET
}
'@).Replace('QUIET', $quiet)
$form = New-Object Fields
$form.Text = $env:HAMNAVA_TEST_TITLE
$form.Plain('edit', 'EDIT', 0x80)
$form.Plain('lines', 'EDIT', 0x1004)
$form.Plain('rich', 'RICHEDIT50W', 0x80)
$form.Plain('richlines', 'RICHEDIT50W', 0x1004)
$form.Plain('combo', 'COMBOBOX', 2)
$form.Own('ownCombo', (New-Object Windows.Forms.ComboBox), $false)
$form.Own('box', (New-Object Windows.Forms.TextBox), $false)
$form.Own('boxlines', (New-Object Windows.Forms.TextBox), $true)
$form.Own('richbox', (New-Object Windows.Forms.RichTextBox), $true)
$form.List()
function Add-Control($kind, $top, $event, $name) {
    $control = New-Object ('Windows.Forms.' + $kind)
    $control.Left = 250; $control.Top = $top; $control.Height = 50
    $control.('Add_' + $event)({ $form.Count($name) }.GetNewClosure())
    $form.Controls.Add($control)
    $control
}
[void](Add-Control 'ListBox' 90 'SelectedIndexChanged' 'ownRow').Items.Add('ownRow')
$tabs = Add-Control 'TabControl' 150 'SelectedIndexChanged' 'tab'
$tabs.TabPages.Add('first'); $tabs.TabPages.Add('tab')
[void](Add-Control 'ListView' 210 'SelectedIndexChanged' 'item').Items.Add('item')
(Add-Control 'RadioButton' 270 'CheckedChanged' 'radio').Text = 'radio'
(Add-Control 'CheckBox' 330 'CheckedChanged' 'check').Text = 'check'
$form.Width = 700
[Windows.Forms.Application]::Run($form)
"#;

    #[tokio::test]
    #[ignore = "Opens a small window of its own, without the focus"]
    async fn live_an_app_hears_of_every_action() {
        let title = format!("Hamnava field test {}", std::process::id());
        let (_own, id) = open_window(FIELDS, &title).await;
        let source = WindowsControls::new();
        let read = source.read(&id).await.unwrap();
        report("fields", &read);
        for (name, verb) in [
            ("edit", ControlVerb::Fill),
            ("lines", ControlVerb::Fill),
            ("rich", ControlVerb::Fill),
            ("richlines", ControlVerb::Fill),
            ("combo", ControlVerb::Fill),
            ("box", ControlVerb::Fill),
            ("boxlines", ControlVerb::Fill),
            ("richbox", ControlVerb::Fill),
            ("ownCombo", ControlVerb::Fill),
            ("row", ControlVerb::Select),
            ("ownRow", ControlVerb::Select),
            ("tab", ControlVerb::Select),
            ("item", ControlVerb::Select),
            ("radio", ControlVerb::Select),
            ("check", ControlVerb::Toggle),
        ] {
            // A field with several lines can also be a document.
            let control = read
                .nodes
                .iter()
                .find(|node| node.name == name && node.verbs.contains(&verb));
            let control = aim(&read, control.unwrap_or_else(|| panic!("no {name}")));
            let text = (verb == ControlVerb::Fill).then_some("new");
            let done = source.act(&control, verb, text).await.unwrap();
            tokio::time::sleep(Duration::from_millis(100)).await;
            let after = source.read(&id).await.unwrap();
            let heard = named(&after, "Heard", ControlRole::Edit).value.as_deref();
            let heard = heard.is_some_and(|heard| heard.contains(&format!(" {name}=1 ")));
            println!("{name}: {done:?}, heard {heard}");
            assert_eq!(heard, done != ActOutcome::Unsupported, "{name}");
        }
    }

    #[tokio::test]
    #[ignore = "Opens a small window of its own, without the focus"]
    async fn live_a_recycled_row_is_refused() {
        let title = format!("Hamnava row test {}", std::process::id());
        let (_own, id) = open_window(RECYCLED, &title).await;
        let source = WindowsControls::new();
        let read = source.read(&id).await.unwrap();
        assert_eq!(named(&read, "Anna", ControlRole::ListItem).name, "Anna");
        let delete = aim(&read, named(&read, "Delete", ControlRole::Button));
        let item = aim(&read, named(&read, "Item", ControlRole::Edit));
        let press = || async {
            let started = std::time::Instant::now();
            let pressed = source.act(&delete, ControlVerb::Press, None).await;
            println!("press in a row: {} ms", started.elapsed().as_millis());
            pressed
        };
        assert!(source.read_part(&id, &delete.key).await.is_ok());
        assert_eq!(press().await.unwrap(), ActOutcome::Sent);
        let filled = source.act(&item, ControlVerb::Fill, Some("Ben")).await;
        assert_eq!(filled.unwrap(), ActOutcome::Confirmed);
        let refused = press().await.unwrap_err().to_string();
        assert!(refused.contains("read the window again"), "{refused}");
        // Nothing else says more than that, not even that it has no such action.
        let part = source.read_part(&id, &delete.key).await;
        let part = part.unwrap_err().to_string();
        assert!(part.contains("read the window again"), "{part}");
        let refused = source.act(&delete, ControlVerb::Toggle, None).await;
        let refused = refused.unwrap_err().to_string();
        assert!(refused.contains("read the window again"), "{refused}");
        // The same identities, and the count shows one press.
        let after = source.read(&id).await.unwrap();
        let again = named(&after, "Delete", ControlRole::Button);
        assert_eq!(again.key, delete.key);
        let count = named(&after, "Count", ControlRole::Edit);
        assert_eq!(count.value.as_deref(), Some("1"));
        assert_eq!(press().await.unwrap(), ActOutcome::Sent);
    }

    /// A grid whose rows and cells are named by their place. The text in the field
    /// becomes the name that its only row shows.
    const GRID: &str = r"
$form = New-Object QuietForm
$form.Text = $env:HAMNAVA_TEST_TITLE
$form.Width = 420
$item = New-Object Windows.Forms.TextBox
$item.AccessibleName = 'Item'
$form.Controls.Add($item)
$count = New-Object Windows.Forms.TextBox
$count.AccessibleName = 'Count'
$count.Text = '0'
$count.Top = 30
$form.Controls.Add($count)
$grid = New-Object Windows.Forms.DataGridView
$grid.AccessibleName = 'Grid'
$grid.Top = 60
$grid.Width = 400
$grid.Height = 120
$grid.AllowUserToAddRows = $false
[void]$grid.Columns.Add('name', 'Name')
$delete = New-Object Windows.Forms.DataGridViewButtonColumn
$delete.HeaderText = 'Delete'
$delete.Text = 'Delete'
$delete.UseColumnTextForButtonValue = $true
[void]$grid.Columns.Add($delete)
[void]$grid.Rows.Add('Anna')
$grid.Add_CellContentClick({ $count.Text = [string](1 + [int]$count.Text) })
$item.Add_TextChanged({ $grid.Rows[0].Cells[0].Value = $item.Text })
$form.Controls.Add($grid)
[Windows.Forms.Application]::Run($form)
";

    #[tokio::test]
    #[ignore = "Opens a small window of its own, without the focus"]
    async fn live_a_grid_row_that_shows_another_value_is_refused() {
        let title = format!("Hamnava grid test {}", std::process::id());
        let (_own, id) = open_window(GRID, &title).await;
        let source = WindowsControls::new();
        let read = source.read(&id).await.unwrap();
        // All of this is from the script above.
        for node in &read.nodes {
            println!("{:?} {:?} {:?}", node.role, node.name, node.verbs);
        }
        let of_delete = |read: &WindowControls| {
            let button = read.nodes.iter().find(|node| {
                node.name.starts_with("Delete Row") && node.verbs.contains(&ControlVerb::Press)
            });
            aim(read, button.expect("no button in the grid"))
        };
        let shows = |read: &WindowControls, name: &str| {
            let mut values = read.nodes.iter().filter_map(|node| node.value.as_deref());
            values.any(|value| value == name)
        };
        assert!(
            shows(&read, "Anna"),
            "the cells keep their values elsewhere"
        );
        let delete = of_delete(&read);
        let pressed = source.act(&delete, ControlVerb::Press, None).await;
        assert_eq!(pressed.unwrap(), ActOutcome::Sent);
        let item = aim(&read, named(&read, "Item", ControlRole::Edit));
        let filled = source.act(&item, ControlVerb::Fill, Some("Ben")).await;
        assert_eq!(filled.unwrap(), ActOutcome::Confirmed);
        // The same control by all its names, in the row of another person.
        let refused = source.act(&delete, ControlVerb::Press, None).await;
        let refused = refused.unwrap_err().to_string();
        assert!(refused.contains("read the window again"), "{refused}");
        let after = source.read(&id).await.unwrap();
        assert!(shows(&after, "Ben"));
        assert_eq!(of_delete(&after), delete);
        let count = named(&after, "Count", ControlRole::Edit);
        assert_eq!(count.value.as_deref(), Some("1"), "pressed once");
    }

    /// Each field counts its own input events in the title. The last ones are
    /// editors that look like an empty or a plain field in every way they can.
    const PAGE: &str = "<!doctype html><title>TITLE</title>
<input aria-label='input'><input aria-label='input full' value=old>
<textarea aria-label='area'></textarea><textarea aria-label='area full'>old</textarea>
<div contenteditable role=textbox aria-label='editor'></div>
<div contenteditable role=textbox aria-label='editor full'>old</div>
<div contenteditable role=textbox aria-multiline=false aria-invalid=false aria-label='editor single'></div>
<div contenteditable role=textbox aria-multiline=false aria-invalid=false aria-label='editor single full'>old</div>
<a href='#help'>Help</a>
<ul><li><span>Anna</span> <button>Delete</button> <button aria-expanded=false>More</button></ul>
<table border=1><tr><th>No<th>Who<th>What<tr><td>1<td>Mia<td><button>Erase</button><tr><td>2<td>Zoe<td><button>Erase</button></table>
<script>const n={};for(const e of document.querySelectorAll('[aria-label]'))e.addEventListener('input',()=>{
const k=e.getAttribute('aria-label').replaceAll(' ','_');n[k]=(n[k]||0)+1;
if(k=='area_full'){document.querySelector('span').textContent='Ben';const [,a,,,b]=document.querySelectorAll('td');a.textContent='Zoe';b.textContent='Mia';}
document.title='TITLE'+Object.entries(n).map(([k,v])=>' '+k+'='+v).join('')+' .'})</script>";

    /// A browser with a profile of its own, so none of the user's windows is
    /// touched. Ending it ends its helpers, and the profile is removed.
    struct OwnBrowser(Option<OwnWindow>, std::path::PathBuf);
    impl Drop for OwnBrowser {
        fn drop(&mut self) {
            drop(self.0.take());
            for _ in 0..50 {
                if std::fs::remove_dir_all(&self.1).is_ok() {
                    break;
                }
                std::thread::sleep(Duration::from_millis(100));
            }
        }
    }

    impl OwnBrowser {
        fn process(&self) -> Option<u32> {
            self.0.as_ref().map(|window| window.0.id())
        }
    }

    fn open_page(title: &str) -> OwnBrowser {
        let folder = std::env::temp_dir().join(title.replace(' ', "-"));
        std::fs::create_dir_all(&folder).unwrap();
        let page = folder.join("page.html");
        std::fs::write(&page, PAGE.replace("TITLE", title)).unwrap();
        let browser = [
            r"C:\Program Files\Google\Chrome\Application\chrome.exe",
            r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe",
        ]
        .into_iter()
        .find(|path| std::path::Path::new(path).exists())
        .expect("needs Chrome or Edge");
        // SAFETY: no pointers.
        let (width, height) =
            unsafe { (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN)) };
        let mut profile = std::ffi::OsString::from("--user-data-dir=");
        profile.push(folder.join("profile"));
        let child = std::process::Command::new(browser)
            .arg(profile)
            .args(["--no-first-run", "--no-default-browser-check"])
            // A covered window would show no controls.
            .arg("--disable-features=CalculateNativeWinOcclusion")
            .args(["--new-window", "--window-size=520,640"])
            .arg(format!(
                "--window-position={},{}",
                width - 540,
                height - 700
            ))
            .show_window(u16::try_from(SW_SHOWNOACTIVATE).unwrap())
            .arg(&page)
            .spawn()
            .unwrap();
        OwnBrowser(Some(OwnWindow(child)), folder)
    }

    async fn title_of(id: &str) -> String {
        let windows = WindowsWindowManager.list().await.unwrap();
        let window = windows.into_iter().find(|window| window.id == id);
        window.map(|window| window.title).unwrap_or_default()
    }

    #[tokio::test]
    #[ignore = "Opens a browser window of its own, which may take the focus"]
    async fn live_a_page_hears_of_every_fill() {
        let title = format!("Hamnava page test {}", std::process::id());
        let own = open_page(&title);
        let mut id = None;
        for _ in 0..300 {
            tokio::time::sleep(Duration::from_millis(100)).await;
            let windows = WindowsWindowManager.list().await.unwrap();
            id = windows.into_iter().find(|w| w.title.starts_with(&title));
            if id.is_some() {
                break;
            }
        }
        let id = id.expect("the page did not open").id;
        // The title could be that of a page somewhere else.
        let window = id.parse::<usize>().unwrap() as _;
        assert_eq!(Some(read::process_of(window)), own.process());
        println!("took the focus: {}", own.process().is_some_and(has_focus));
        let source = WindowsControls::new();
        let read = source.read(&id).await.unwrap();
        report("page", &read);
        let link = named(&read, "Help", ControlRole::Link);
        assert_eq!(link.value, None, "only an address");
        // On a thread of its own, as it uses COM.
        let of = id.clone();
        let framework =
            std::thread::spawn(move || read::framework_of(&of, "Help", ControlRole::Link));
        println!("link shown by {:?}", framework.join().unwrap());
        let delete = aim(&read, named(&read, "Delete", ControlRole::Button));
        let pressed = source.act(&delete, ControlVerb::Press, None).await;
        assert_eq!(pressed.unwrap(), ActOutcome::Sent, "the row is the same");
        let more = aim(&read, named(&read, "More", ControlRole::Button));
        let closed = source.act(&more, ControlVerb::Collapse, None).await;
        assert_eq!(closed.unwrap(), ActOutcome::Confirmed);
        let erase = aim(&read, named(&read, "Erase", ControlRole::Button));
        let pressed = source.act(&erase, ControlVerb::Press, None).await;
        assert_eq!(pressed.unwrap(), ActOutcome::Sent, "the row is the same");
        // The browser's own address bar comes first and is no page.
        let bar = read.nodes.iter().find(|n| n.role == ControlRole::Edit);
        let bar = aim(&read, bar.unwrap());
        assert_ne!(bar.name, "input");
        let filled = source.act(&bar, ControlVerb::Fill, Some("new")).await;
        assert_eq!(filled.unwrap(), ActOutcome::Confirmed);
        for name in [
            "input",
            "input full",
            "area",
            "area full",
            "editor",
            "editor full",
            "editor single",
            "editor single full",
        ] {
            let field = aim(&read, named(&read, name, ControlRole::Edit));
            let started = std::time::Instant::now();
            let filled = source.act(&field, ControlVerb::Fill, Some("new")).await;
            let took = started.elapsed().as_millis();
            let filled = filled.unwrap();
            let heard = format!(" {}=1 ", name.replace(' ', "_"));
            let mut counted = false;
            for _ in 0..20 {
                counted = title_of(&id).await.contains(&heard);
                if counted || filled == ActOutcome::Unsupported {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
            println!("{name}: {filled:?}, heard {counted}, {took} ms");
            assert_eq!(counted, filled != ActOutcome::Unsupported, "{name}");
            assert!(!name.starts_with("editor") || !counted);
            if name.ends_with("full") && !name.starts_with("editor") {
                assert_eq!(filled, ActOutcome::Confirmed, "{name}");
            }
        }
        // The page gave the rows other texts when it heard of "area full".
        for (button, verb) in [
            (&delete, ControlVerb::Press),
            (&erase, ControlVerb::Press),
            // Not even that it is closed already.
            (&more, ControlVerb::Collapse),
        ] {
            let refused = source.act(button, verb, None).await;
            let refused = refused.unwrap_err().to_string();
            assert!(refused.contains("read the window again"), "{refused}");
        }
    }

    #[tokio::test]
    #[ignore = "Open Notepad and Chrome before running"]
    async fn live_reads_notepad() {
        let (_, read) = live_read("notepad").await;
        assert!(read.nodes.iter().any(|node| {
            matches!(node.role, ControlRole::Edit | ControlRole::Document)
                && node.verbs.contains(&ControlVerb::Fill)
        }));
    }

    #[tokio::test]
    #[ignore = "Open Notepad and Chrome before running"]
    async fn live_wakes_chrome() {
        let (source, first) = live_read("chrome").await;
        assert!(first.nodes.len() >= 50);
        // The best of a few: other work on the PC makes single reads twice as
        // slow. Waking waits 250 ms between its reads, so a window that is woken
        // again each time, or not read in one request, does not stay below this.
        let mut best = u32::MAX;
        for _ in 0..5 {
            let again = source.read(&first.window_id).await.unwrap();
            report("chrome again", &again);
            best = best.min(again.read_ms);
        }
        assert!(best < 500, "{best} ms");
    }

    #[test]
    fn a_wait_that_ends_during_a_press_is_sent_and_unknown_for_the_rest() {
        assert_eq!(
            act_result(ControlVerb::Press, Err(Failure::Unfinished)).unwrap(),
            ActOutcome::Sent
        );
        for verb in [
            ControlVerb::Fill,
            ControlVerb::Toggle,
            ControlVerb::Select,
            ControlVerb::Expand,
            ControlVerb::Collapse,
            ControlVerb::Focus,
        ] {
            let error = act_result(verb, Err(Failure::Unfinished)).unwrap_err();
            assert!(error.to_string().contains("unknown"));
        }
        // Before the action nothing was sent, a press included.
        for verb in [ControlVerb::Press, ControlVerb::Fill] {
            let error = act_result(verb, Err(Failure::TimedOut)).unwrap_err();
            assert!(error.to_string().contains("nothing was done"));
        }
        let refused = Err(Failure::Refused(unavailable("controls are busy")));
        assert!(act_result(ControlVerb::Press, refused).is_err());
    }
}
