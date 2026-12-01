// Checks the passcode gate, storage, dialogs and the lock-screen timer panel, in a private data folder.
// Usage: DialogProbe <StandUp.exe> <output folder>
using System;
using System.Diagnostics;
using System.Drawing;
using System.Drawing.Imaging;
using System.IO;
using System.Linq;
using System.Reflection;
using System.Runtime.InteropServices;
using System.Threading;
using System.Windows.Forms;

static class DialogProbe
{
    [DllImport("user32.dll")] static extern bool SetProcessDPIAware();

    static Assembly app;
    static string outDir;
    static int failures;
    const BindingFlags Any = BindingFlags.Public | BindingFlags.NonPublic | BindingFlags.Static | BindingFlags.Instance;

    static void Check(string name, bool ok)
    {
        Console.WriteLine((ok ? "pass  " : "FAIL  ") + name);
        if (!ok) failures++;
    }

    static Type T(string name) { return app.GetType("StandUp." + name, true); }
    static object New(string name, params object[] args) { return Activator.CreateInstance(T(name), BindingFlags.Public | BindingFlags.NonPublic | BindingFlags.Instance, null, args, null); }
    static object Call(object target, string method, params object[] args) { return target.GetType().GetMethod(method, Any).Invoke(target, args); }
    static object CallStatic(string type, string method, params object[] args) { return T(type).GetMethod(method, Any).Invoke(null, args); }

    static void Shoot(Form form, string file)
    {
        form.Show();
        Application.DoEvents();
        using (var bmp = new Bitmap(form.Width, form.Height))
        {
            form.DrawToBitmap(bmp, new Rectangle(Point.Empty, form.Size));
            bmp.Save(Path.Combine(outDir, file), ImageFormat.Png);
        }
    }

    static TextBox[] Boxes(Control root)
    {
        return root.Controls.Cast<Control>().SelectMany(c => (c is TextBox ? new[] { (TextBox)c } : new TextBox[0]).Concat(Boxes(c))).ToArray();
    }

    static System.Collections.Generic.IEnumerable<Control> AllControls(Control root)
    {
        return root.Controls.Cast<Control>().SelectMany(c => new[] { c }.Concat(AllControls(c)));
    }

    [STAThread]
    static int Main(string[] args)
    {
        SetProcessDPIAware();
        string exe = Path.GetFullPath(args[0]);
        outDir = Path.GetFullPath(args[1]);
        string data = Path.Combine(outDir, "dialogdata");
        if (Directory.Exists(data)) Directory.Delete(data, true);
        Directory.CreateDirectory(data);
        Application.EnableVisualStyles();

        app = Assembly.LoadFrom(exe);
        T("Paths").GetProperty("DataDir", Any).SetValue(null, data);

        File.WriteAllLines(Path.Combine(data, "history.csv"), new[]
        {
            DateTime.Today.AddDays(-1).AddHours(10).ToString("yyyy-MM-dd'T'HH:mm:ss") + ",break,120",
            DateTime.Today.AddHours(9).ToString("yyyy-MM-dd'T'HH:mm:ss") + ",break,120",
            DateTime.Today.AddHours(9).AddMinutes(1).ToString("yyyy-MM-dd'T'HH:mm:ss") + ",snooze,120",
            "garbage line",
            DateTime.Today.AddHours(10).ToString("yyyy-MM-dd'T'HH:mm:ss") + ",break,120"
        });
        object history = New("History");
        Check("history counts today's breaks", (int)T("History").GetProperty("BreaksToday").GetValue(history) == 2);

        object settings = New("AppSettings");
        Check("no passcode until one is set", !(bool)T("AppSettings").GetProperty("HasPasscode").GetValue(settings));
        Call(settings, "SetPasscode", "4321");
        Call(settings, "Save");
        object loaded = CallStatic("AppSettings", "Load");
        Check("right passcode accepted after reload", (bool)Call(loaded, "CheckPasscode", "4321"));
        Check("wrong passcode refused", !(bool)Call(loaded, "CheckPasscode", "1234"));
        Check("passcode is not stored in clear", !File.ReadAllText(Path.Combine(data, "settings.ini")).Contains("4321"));

        var exit = (Form)New("PasscodeForm", loaded, "Enter your passcode to close StandUp.");
        Shoot(exit, "dialog-exit.png");
        Boxes(exit)[0].Text = "wrong";
        ((Button)exit.AcceptButton).PerformClick();
        Check("exit dialog refuses wrong passcode", exit.DialogResult != DialogResult.OK);
        Boxes(exit)[0].Text = "4321";
        ((Button)exit.AcceptButton).PerformClick();
        Check("exit dialog accepts right passcode", exit.DialogResult == DialogResult.OK);
        exit.Dispose();

        var change = (Form)New("SetPasscodeForm", loaded, "Choose the passcode needed to close StandUp.");
        Shoot(change, "dialog-passcode.png");
        TextBox[] boxes = Boxes(change);
        boxes[0].Text = "nope"; boxes[1].Text = "5555"; boxes[2].Text = "5555";
        ((Button)change.AcceptButton).PerformClick();
        Check("changing passcode needs the current one", change.DialogResult != DialogResult.OK);
        change.Dispose();

        object fresh = New("AppSettings");
        Check("new installs: 1-minute short breaks", (decimal)T("AppSettings").GetField("BreakMinutes").GetValue(fresh) == 1m);
        Check("new installs: 2 snoozes allowed", (int)T("AppSettings").GetField("MaxSnoozes").GetValue(fresh) == 2);
        T("AppSettings").GetField("MaxSnoozes").SetValue(loaded, 4);
        Call(loaded, "Save");
        Check("snooze count is saved", (int)T("AppSettings").GetField("MaxSnoozes").GetValue(CallStatic("AppSettings", "Load")) == 4);
        Check("snooze count reaches the break rules", (int)T("EngineConfig").GetField("MaxSnoozes").GetValue(Call(loaded, "ToEngineConfig")) == 4);
        T("AppSettings").GetField("MaxSnoozes").SetValue(loaded, 2);

        var settingsForm = (Form)New("SettingsForm", loaded, false);
        Shoot(settingsForm, "dialog-settings.png");
        Check("no lock-screen timer in Settings", !AllControls(settingsForm).Any(c => c.Text.Contains("ock-screen")));
        Check("Settings has three bold group headings", AllControls(settingsForm).OfType<Label>().Count(l => l.Font.Bold) == 3);
        Check("pictures stay out of the main Settings", !AllControls(settingsForm).Any(c => c.Text.Contains("Add pictures")));
        Check("Settings has no Save or Cancel button", !AllControls(settingsForm).OfType<Button>().Any(b => b.Text == "Save" || b.Text == "Cancel"));

        // Changing a value saves it at once and lights only that row's check mark, which then fades.
        NumericUpDown[] numbers = AllControls(settingsForm).OfType<NumericUpDown>().ToArray();
        Control[] marks = AllControls(settingsForm).Where(c => c.GetType().Name == "SavedMark").ToArray();
        Func<Control, bool> lit = m => (bool)m.GetType().GetProperty("IsLit").GetValue(m);
        Check("every setting has a check mark beside it (" + marks.Length + ")", marks.Length == 7 && numbers.Length == 6);
        Check("no check marks before anything changes", !marks.Any(m => lit(m)));
        numbers[0].Value = 45;
        Shoot(settingsForm, "autosave-settings.png");
        Check("short break 'every' saved without pressing anything", (decimal)T("AppSettings").GetField("WorkMinutes").GetValue(CallStatic("AppSettings", "Load")) == 45m);
        Check("its check mark shows, and only that one", lit(numbers[0].Parent.Controls[1]) && marks.Count(m => lit(m)) == 1);
        numbers[4].Value = 3;
        Check("snooze length saved too", (decimal)T("AppSettings").GetField("SnoozeMinutes").GetValue(CallStatic("AppSettings", "Load")) == 3m);
        var fade = Stopwatch.StartNew();
        while (fade.ElapsedMilliseconds < 1200) { Application.DoEvents(); Thread.Sleep(20); }
        Check("check mark still there after 1.2s", lit(numbers[4].Parent.Controls[1]));
        while (fade.ElapsedMilliseconds < 2800) { Application.DoEvents(); Thread.Sleep(20); }
        Check("check marks have faded away after 2.8s", !marks.Any(m => lit(m)) && marks.All(m => m.ForeColor.ToArgb() == m.BackColor.ToArgb()));
        numbers[2].Text = "150";
        var typing = Stopwatch.StartNew();
        while (typing.ElapsedMilliseconds < 1000) { Application.DoEvents(); Thread.Sleep(20); }
        Check("a typed number saves after a short pause", (decimal)T("AppSettings").GetField("LongEveryMinutes").GetValue(CallStatic("AppSettings", "Load")) == 150m && lit(numbers[2].Parent.Controls[1]));
        settingsForm.Dispose();

        var advancedForm = (Form)New("AdvancedForm", loaded, false);
        Shoot(advancedForm, "dialog-advanced.png");
        Check("Advanced settings has no Save or Cancel button", !AllControls(advancedForm).OfType<Button>().Any(b => b.Text == "Save" || b.Text == "Cancel"));
        NumericUpDown snoozeCount = AllControls(advancedForm).OfType<NumericUpDown>().ElementAt(1);
        snoozeCount.Value = 3;
        Check("snooze count saved at once with a check mark", (int)T("AppSettings").GetField("MaxSnoozes").GetValue(CallStatic("AppSettings", "Load")) == 3 && lit(snoozeCount.Parent.Controls[1]));
        AllControls(advancedForm).OfType<ComboBox>().First().SelectedIndex = 1;
        Application.DoEvents();
        Check("picking a language saves it and closes to reopen in it", (string)T("AppSettings").GetField("Language").GetValue(CallStatic("AppSettings", "Load")) == "es"
            && (bool)advancedForm.GetType().GetProperty("LanguageChanged").GetValue(advancedForm));
        advancedForm.Dispose();
        var reopened = (Form)New("AdvancedForm", loaded, true);
        Shoot(reopened, "autosave-language-es.png");
        Check("reopened window shows the check by Language", lit(AllControls(reopened).OfType<ComboBox>().First().Parent.Controls[1]));
        reopened.Dispose();
        T("AppSettings").GetField("Language").SetValue(loaded, "en");
        T("AppSettings").GetField("MaxSnoozes").SetValue(loaded, 2);
        Call(loaded, "Save");
        T("L10n").GetProperty("Language", Any).SetValue(null, "en");

        foreach (string lang in new[] { "en", "es", "vi" })
        {
            T("L10n").GetProperty("Language", Any).SetValue(null, lang);
            var s = (Form)New("SettingsForm", loaded, false);
            Shoot(s, "i18n-settings-" + lang + ".png");
            s.Dispose();
            var a = (Form)New("AdvancedForm", loaded, false);
            Shoot(a, "i18n-advanced-" + lang + ".png");
            if (lang == "en") Check("pictures, language and snooze count are in Advanced settings", AllControls(a).Any(c => c.Text == "Add pictures...") && AllControls(a).OfType<ComboBox>().Any() && AllControls(a).Any(c => c.Text == "Snoozes allowed per break"));
            a.Dispose();
            var h = (Form)New("HistoryForm", New("History"));
            Shoot(h, "i18n-history-" + lang + ".png");
            h.Dispose();
        }
        T("L10n").GetProperty("Language", Any).SetValue(null, "en");

        // A spread of days for the chart, seeded after the count check above.
        var seeded = new System.Collections.Generic.List<string>();
        var rng = new Random(4);
        for (int d = 1; d < 40; d++)
        {
            if (d % 7 == 6 || d % 7 == 0) continue;
            string stamp = DateTime.Today.AddDays(-d).AddHours(10).ToString("yyyy-MM-dd'T'HH:mm:ss");
            for (int b = rng.Next(2, 7); b > 0; b--) seeded.Add(stamp + ",break,120");
            for (int z = rng.Next(0, 3); z > 0; z--) seeded.Add(stamp + ",snooze,120");
        }
        File.AppendAllLines(Path.Combine(data, "history.csv"), seeded);
        object busyHistory = New("History");
        var historyForm = (Form)New("HistoryForm", busyHistory);
        Shoot(historyForm, "dialog-history.png");
        Control chart = AllControls(historyForm).First(c => c.GetType().Name == "HistoryChart");
        typeof(Control).GetMethod("OnMouseMove", Any).Invoke(chart, new object[] { new MouseEventArgs(MouseButtons.None, 0, chart.Width * 2 / 3, 120, 0) });
        Shoot(historyForm, "dialog-history-hover.png");
        AllControls(historyForm).OfType<RadioButton>().First(r => r.Text == "Snoozes").Checked = true;
        Shoot(historyForm, "dialog-history-snoozes.png");
        AllControls(historyForm).OfType<RadioButton>().First(r => r.Text == "Raw data").Checked = true;
        Shoot(historyForm, "dialog-history-raw.png");
        Check("raw data view shows the table, not the chart", !chart.Visible && AllControls(historyForm).OfType<ListView>().First().Visible);
        historyForm.Dispose();

        string picDir = Path.Combine(data, "incoming");
        Directory.CreateDirectory(picDir);
        string goodPng = Path.Combine(picDir, "good.png");
        using (var bmp = new Bitmap(40, 30)) bmp.Save(goodPng, ImageFormat.Png);
        string goodJfif = Path.Combine(picDir, "saved from browser.jfif");
        using (var bmp = new Bitmap(40, 30)) bmp.Save(goodJfif, ImageFormat.Jpeg);
        string junk = Path.Combine(picDir, "broken.jpg");
        File.WriteAllText(junk, "this is not a picture");
        var added = (string[])CallStatic("PhotoPool", "AddFiles", new object[] { new[] { goodPng, goodJfif, junk } });
        Check("unreadable picture is rejected by name", added.Length == 1 && added[0] == "broken.jpg");
        Check("readable pictures join the pool", (int)T("PhotoPool").GetProperty("UserCount", Any).GetValue(null) == 2);
        CallStatic("PhotoPool", "AddFiles", new object[] { new[] { goodPng } });
        Check("adding the same name again keeps both", File.Exists(Path.Combine(data, "photos", "good (2).png")));
        foreach (string f in Directory.GetFiles(Path.Combine(data, "photos"))) File.Delete(f);

        object pool = New("PhotoPool");
        var seen = new System.Collections.Generic.HashSet<string>();
        string previous = null;
        bool repeated = false;
        for (int i = 0; i < 200; i++)
        {
            using (var bmp = (Bitmap)Call(pool, "Next"))
            {
                var field = pool.GetType().GetField("_last", Any);
                string name = (string)field.GetValue(pool);
                repeated |= name == previous;
                previous = name;
                seen.Add(name);
            }
        }
        Check("all 24 pictures are in the pool (saw " + seen.Count + ")", seen.Count == 24);
        Check("the same picture never shows twice in a row", !repeated);

        // Captions are drawn by the app now, in the language in use: save a few to look at.
        MethodInfo loadPicture = T("PhotoPool").GetMethod("Load", Any);
        foreach (string[] sample in new[] { new[] { "en", "photo.shared.cat01.png" }, new[] { "es", "photo.es.baby02.png" }, new[] { "vi", "photo.vi.babydog02.png" }, new[] { "vi", "long.jumping-jacks.png" } })
        {
            T("L10n").GetProperty("Language", Any).SetValue(null, sample[0]);
            using (var picture = (Bitmap)loadPicture.Invoke(null, new object[] { sample[1] }))
            {
                Check("captioned " + sample[1] + " in " + sample[0] + " is 1200 x 900", picture != null && picture.Width == 1200 && picture.Height == 900);
                if (picture != null) picture.Save(Path.Combine(outDir, "caption-" + sample[0] + "-" + sample[1].Replace("photo.", "") ), ImageFormat.Png);
            }
        }
        T("L10n").GetProperty("Language", Any).SetValue(null, "en");

        // Long breaks: their own six pictures per language, none of them a short-break picture,
        // never the same twice in a row.
        foreach (string lang in new[] { "en", "es", "vi" })
        {
            T("L10n").GetProperty("Language", Any).SetValue(null, lang);
            Check("6 long-break pictures in " + lang, (int)T("PhotoPool").GetProperty("LongCount", Any).GetValue(null) == 6);
        }
        T("L10n").GetProperty("Language", Any).SetValue(null, "en");
        Func<Bitmap, string> fingerprint = b =>
        {
            var sb = new System.Text.StringBuilder();
            for (int y = 40; y < b.Height; y += 97) for (int x = 40; x < b.Width; x += 97) sb.Append(b.GetPixel(x, y).ToArgb()).Append(',');
            return sb.ToString();
        };
        var shortPrints = new System.Collections.Generic.HashSet<string>();
        object shortPool = New("PhotoPool");
        for (int i = 0; i < 150; i++) using (var b = (Bitmap)Call(shortPool, "Next")) shortPrints.Add(fingerprint(b));
        object longPool = New("PhotoPool");
        var longSeen = new System.Collections.Generic.HashSet<string>();
        string lastLong = null;
        bool longRepeated = false, overlapsShort = false, allPictures = true;
        for (int i = 0; i < 60; i++)
        {
            using (var b = (Bitmap)Call(longPool, "NextLong"))
            {
                allPictures &= b != null && b.Width == 1200 && b.Height == 900;
                overlapsShort |= shortPrints.Contains(fingerprint(b));
            }
            string name = (string)longPool.GetType().GetField("_lastLong", Any).GetValue(longPool);
            longRepeated |= name == lastLong;
            lastLong = name;
            longSeen.Add(name);
        }
        Check("long-break pictures are still pictures (" + longSeen.Count + " different seen)", allPictures && longSeen.Count == 6);
        Check("no long-break picture is also a short-break picture", !overlapsShort && shortPrints.Count == 24);
        Check("the same long-break picture never shows twice in a row", !longRepeated);

        // Draw a long-break screen off-screen: its own picture, and the status line says input won't restart it.
        object config = New("EngineConfig");
        T("EngineConfig").GetField("WorkSeconds").SetValue(config, 10);
        T("EngineConfig").GetField("LongEverySeconds").SetValue(config, 10);
        object engine = New("BreakEngine", config);
        DateTime t0 = DateTime.UtcNow;
        Call(engine, "Start", t0);
        for (int s = 1; s <= 12; s++) Call(engine, "Tick", t0.AddSeconds(s));
        Check("a long break is under way", (bool)T("BreakEngine").GetProperty("IsLongBreak").GetValue(engine) && T("BreakEngine").GetProperty("Phase").GetValue(engine).ToString() == "Break");
        var longPhoto = (Bitmap)Call(longPool, "NextLong");
        Action noSnooze = delegate { };
        var overlay = (Form)Activator.CreateInstance(T("OverlayForm"), Any, null, new object[] { Screen.PrimaryScreen, longPhoto, "fact.1", engine, noSnooze, new Random(1) }, null);
        IntPtr handle = overlay.Handle;
        using (var shot = new Bitmap(overlay.ClientSize.Width, overlay.ClientSize.Height))
        {
            overlay.DrawToBitmap(shot, new Rectangle(Point.Empty, overlay.ClientSize));
            shot.Save(Path.Combine(outDir, "long-break-screen.png"), ImageFormat.Png);
        }
        // Health sentences under the picture: ten in every language, each short.
        foreach (string lang in new[] { "en", "es", "vi" })
        {
            T("L10n").GetProperty("Language", Any).SetValue(null, lang);
            MethodInfo text = T("L10n").GetMethod("T", new[] { typeof(string) });
            string[] facts = Enumerable.Range(1, 10).Select(i => (string)text.Invoke(null, new object[] { "fact." + i })).ToArray();
            Check("10 short health sentences in " + lang + " (longest " + facts.Max(f => f.Length) + " chars)", facts.All(f => !f.StartsWith("fact.") && f.Length <= 80) && facts.Distinct().Count() == 10);
        }
        T("L10n").GetProperty("Language", Any).SetValue(null, "en");
        overlay.Dispose();
        longPhoto.Dispose();


        // The right-click menu: actions only, no "Next break in" or "Breaks today" lines.
        object tray = New("TrayApp", loaded, New("TestOptions"));
        var icon = (NotifyIcon)tray.GetType().GetField("_tray", Any).GetValue(tray);
        Func<string[]> menuItems = () => icon.ContextMenuStrip.Items.Cast<ToolStripItem>().Where(i => i.Available).Select(i => i is ToolStripSeparator ? "---" : i.Text).ToArray();
        Call(tray, "RefreshTray");
        string[] items = menuItems();
        Console.WriteLine("      tray menu: " + string.Join(" | ", items));
        Check("tray menu: no status lines and no Take a break now", items.SequenceEqual(new[] { "Pause breaks", "Settings...", "History...", "---", "Exit..." }));
        var pauseMenu = icon.ContextMenuStrip.Items.Cast<ToolStripItem>().OfType<ToolStripMenuItem>().First(i => i.Text == "Pause breaks");
        string[] lengths = pauseMenu.DropDownItems.Cast<ToolStripItem>().Select(i => i.Text).ToArray();
        Console.WriteLine("      pause choices: " + string.Join(" | ", lengths));
        Check("pause choices: 5, 10, 15, 30 minutes, 1 hour, Custom", lengths.SequenceEqual(new[] { "5 minutes", "10 minutes", "15 minutes", "30 minutes", "1 hour", "Custom..." }));

        // Custom pause: the box starts from the length used last time, which is saved with the settings.
        var pauseForm = (Form)New("PauseForm", 75);
        Shoot(pauseForm, "dialog-pause-custom.png");
        Check("Custom pause box starts from the given length", (int)pauseForm.GetType().GetProperty("Minutes").GetValue(pauseForm) == 75);
        pauseForm.Dispose();
        Check("custom pause length defaults to 45 minutes", (int)T("AppSettings").GetField("CustomPauseMinutes").GetValue(New("AppSettings")) == 45);
        T("AppSettings").GetField("CustomPauseMinutes").SetValue(loaded, 75);
        Call(loaded, "Save");
        Check("the last custom pause length is remembered", (int)T("AppSettings").GetField("CustomPauseMinutes").GetValue(CallStatic("AppSettings", "Load")) == 75);
        Console.WriteLine("      hover tip: " + icon.Text);
        Check("hover tip says StandUp is active, with no minutes", icon.Text == "StandUp is active" && !icon.Text.Contains("min"));

        // Pausing from the menu: the tip says until when, and "Resume breaks now" appears.
        pauseMenu.DropDownItems[3].PerformClick();   // 30 minutes
        object trayEngine = tray.GetType().GetField("_engine", Any).GetValue(tray);
        var until = ((DateTime)T("BreakEngine").GetProperty("PausedUntil").GetValue(trayEngine)).ToLocalTime();
        items = menuItems();
        Console.WriteLine("      while paused: " + string.Join(" | ", items) + "  /  tip: " + icon.Text);
        Check("pausing for 30 minutes pauses breaks", (bool)T("BreakEngine").GetProperty("IsUserPaused").GetValue(trayEngine) && Math.Abs((until - DateTime.Now).TotalMinutes - 30) < 1);
        Check("the tip says until when breaks are paused", icon.Text == "StandUp: Breaks paused until " + until.ToString("t", System.Globalization.CultureInfo.GetCultureInfo("en-US")));
        Check("\"Resume breaks now\" shows while paused", items.Contains("Resume breaks now"));
        icon.ContextMenuStrip.Items.Cast<ToolStripItem>().First(i => i.Text == "Resume breaks now").PerformClick();
        Check("resuming ends the pause and hides \"Resume breaks now\"", !(bool)T("BreakEngine").GetProperty("IsUserPaused").GetValue(trayEngine) && !menuItems().Contains("Resume breaks now") && icon.Text == "StandUp is active");
        Call(tray, "Shutdown");

        Check("lock-screen timer code is gone", app.GetType("StandUp.LockScreenTimer") == null && app.GetType("StandUp.LockTimerForm") == null);

        Console.WriteLine(failures == 0 ? "ALL PASSED" : failures + " FAILED");
        return failures;
    }
}
