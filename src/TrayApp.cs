using System;
using System.Collections.Generic;
using System.Drawing;
using System.Runtime.InteropServices;
using System.Windows.Forms;
using Microsoft.Win32;

namespace StandUp
{
    sealed class TestOptions
    {
        public int? WorkSeconds, BreakSeconds, SnoozeSeconds, ExitAfterSeconds, IdleSeconds, LongEverySeconds;
        public string Language;
    }

    sealed class TrayApp : ApplicationContext
    {
        static readonly TimeSpan PresentingCheckEvery = TimeSpan.FromSeconds(2);
        // The clock ticks 4 times a second while a break is on screen (the countdown, keeping it on top),
        // and once a second the rest of the time, so StandUp wakes the computer as little as it can.
        const int BreakTickMs = 250, WorkTickMs = 1000;
        static readonly TimeSpan PresentingEndDelay = TimeSpan.FromSeconds(10);   // ride out a slide show that is restarted

        [StructLayout(LayoutKind.Sequential)]
        struct LastInputInfo { public uint Size; public uint Time; }

        [DllImport("user32.dll")]
        static extern bool GetLastInputInfo(ref LastInputInfo info);

        readonly AppSettings _settings;
        readonly TestOptions _test;
        readonly BreakEngine _engine;
        readonly History _history = new History();
        readonly PhotoPool _photos = new PhotoPool();
        readonly Random _random = new Random();
        readonly FactDeck _facts;
        readonly List<OverlayForm> _overlays = new List<OverlayForm>();
        readonly NotifyIcon _tray;
        readonly ToolStripMenuItem _pauseItem, _customPauseItem, _resumeItem, _settingsItem, _historyItem, _exitItem;
        // Pause choices for a game or a meeting, in minutes; "Custom..." takes any length.
        static readonly int[] PauseMinutes = { 5, 10, 15, 30, 60 };
        readonly Timer _timer;

        InputGuard _guard;
        Bitmap _photo;
        int _topmostCountdown;
        DateTime _lastPresentingCheck;
        DateTime _lastPresentingSeen;
        bool _dialogOpen;

        public TrayApp(AppSettings settings, TestOptions test)
        {
            _settings = settings;
            _test = test;
            _facts = new FactDeck(_random);
            _engine = new BreakEngine(BuildConfig());
            _engine.PhaseChanged += OnPhaseChanged;
            _engine.BreakStarted += isLong =>
            {
                Chime.BreakStart(isLong);
                Log.Write(isLong ? "long break started" : "break started");
            };
            _engine.BreakCompleted += (at, seconds) =>
            {
                _history.RecordBreak(at, seconds);
                Chime.BreakEnd(_engine.IsLongBreak);   // still set while the break that just ended is reported
                Log.Write("break completed");
            };
            _engine.Snoozed += at => _history.RecordSnooze(at, _engine.CurrentSnoozeSeconds);

            var menu = new ContextMenuStrip();
            _pauseItem = new ToolStripMenuItem();
            foreach (int minutes in PauseMinutes)
            {
                int length = minutes;
                _pauseItem.DropDownItems.Add(new ToolStripMenuItem("", null, delegate { PauseBreaks(length); }) { Tag = length });
            }
            _customPauseItem = new ToolStripMenuItem("", null, delegate { PauseCustom(); });
            _pauseItem.DropDownItems.Add(_customPauseItem);
            _resumeItem = new ToolStripMenuItem("", null, delegate { ResumeBreaks(); }) { Visible = false };
            _settingsItem = new ToolStripMenuItem("", null, delegate { OpenSettings(); });
            _historyItem = new ToolStripMenuItem("", null, delegate { OpenHistory(); });
            _exitItem = new ToolStripMenuItem("", null, delegate { TryExit(); });
            menu.Items.Add(_pauseItem);
            menu.Items.Add(_resumeItem);
            menu.Items.Add(_settingsItem);
            menu.Items.Add(_historyItem);
            menu.Items.Add(new ToolStripSeparator());
            menu.Items.Add(_exitItem);
            menu.Opening += delegate { RefreshTray(); };

            _tray = new NotifyIcon
            {
                Icon = Icon.ExtractAssociatedIcon(Application.ExecutablePath),
                Text = "StandUp",
                ContextMenuStrip = menu,
                Visible = true
            };
            _tray.DoubleClick += delegate { OpenHistory(); };
            ApplyLanguage();

            SystemEvents.SessionSwitch += OnSessionSwitch;
            SystemEvents.PowerModeChanged += OnPowerChanged;
            SystemEvents.DisplaySettingsChanged += OnDisplayChanged;

            _engine.Start(DateTime.UtcNow);

            _timer = new Timer { Interval = WorkTickMs };
            _timer.Tick += OnTick;
            _timer.Start();

            if (test.ExitAfterSeconds.HasValue)
            {
                var stop = new Timer { Interval = test.ExitAfterSeconds.Value * 1000 };
                stop.Tick += delegate { stop.Stop(); Shutdown(); };
                stop.Start();
            }
        }

        EngineConfig BuildConfig()
        {
            EngineConfig config = _settings.ToEngineConfig();
            if (_test.WorkSeconds.HasValue) config.WorkSeconds = _test.WorkSeconds.Value;
            if (_test.BreakSeconds.HasValue) config.BreakSeconds = _test.BreakSeconds.Value;
            if (_test.SnoozeSeconds.HasValue) config.SnoozeSeconds = _test.SnoozeSeconds.Value;
            if (_test.LongEverySeconds.HasValue) config.LongEverySeconds = _test.LongEverySeconds.Value;
            return config;
        }

        void ApplyLanguage()
        {
            L10n.Language = _settings.Language;
            _pauseItem.Text = L10n.T("tray.pause");
            foreach (ToolStripItem choice in _pauseItem.DropDownItems)
            {
                if (!(choice.Tag is int)) continue;
                int minutes = (int)choice.Tag;
                choice.Text = minutes < 60 ? L10n.T("tray.pauseMinutes", minutes) : L10n.T("tray.pauseHour");
            }
            _customPauseItem.Text = L10n.T("tray.pauseCustom");
            _resumeItem.Text = L10n.T("tray.resume");
            _settingsItem.Text = L10n.T("tray.settings");
            _historyItem.Text = L10n.T("tray.history");
            _exitItem.Text = L10n.T("tray.exit");
            RefreshTray();
        }

        void OnTick(object sender, EventArgs e)
        {
            DateTime now = DateTime.UtcNow;
            CheckPresenting(now);
            CheckIdle(now);
            _engine.Tick(now);

            foreach (OverlayForm overlay in _overlays) overlay.UpdateClock(now);

            if (_overlays.Count > 0 && --_topmostCountdown <= 0)
            {
                _topmostCountdown = 2;
                foreach (OverlayForm overlay in _overlays) overlay.KeepOnTop();
            }
            RefreshTray();

            int interval = _overlays.Count > 0 ? BreakTickMs : WorkTickMs;
            if (_timer.Interval != interval) _timer.Interval = interval;
        }

        void CheckIdle(DateTime now)
        {
            var info = new LastInputInfo { Size = (uint)Marshal.SizeOf(typeof(LastInputInfo)) };
            if (!GetLastInputInfo(ref info)) return;
            uint idleMs = unchecked((uint)Environment.TickCount - info.Time);
            double limitMs = _test.IdleSeconds.HasValue ? _test.IdleSeconds.Value * 1000.0 : (double)_settings.IdleMinutes * 60000;

            bool idle = idleMs >= limitMs;
            if (idle != _engine.IsIdle && _engine.Phase == Phase.Working) Log.Write(idle ? "idle" : "back from idle");
            _engine.SetIdle(idle, now, now.AddMilliseconds(-idleMs));
        }

        void CheckPresenting(DateTime now)
        {
            // Always look just before a break would start, so one can't slip in between checks.
            bool breakIsDue = _engine.Phase == Phase.Working && now >= _engine.Deadline;
            if (now - _lastPresentingCheck < PresentingCheckEvery && !breakIsDue) return;
            _lastPresentingCheck = now;

            string reason = PresentingDetector.Detect();
            if (reason != null)
            {
                if (!_engine.IsPresenting) Log.Write("presenting: " + reason);
                _lastPresentingSeen = now;
                _engine.SetPresenting(true, now);
            }
            else if (_engine.IsPresenting && now - _lastPresentingSeen >= PresentingEndDelay)
            {
                Log.Write("presenting ended");
                _engine.SetPresenting(false, now);
            }
        }

        void OnPhaseChanged()
        {
            Log.Write("phase " + _engine.Phase + " snoozes=" + _engine.SnoozesUsed);

            if (_engine.Phase == Phase.Break) ShowOverlays();
            else HideOverlays();
        }

        void ShowOverlays()
        {
            if (_overlays.Count > 0) return;

            // Long breaks get their own pictures of a dog exercising; short ones a funny picture.
            _photo = (_engine.IsLongBreak ? _photos.NextLong() : null) ?? _photos.Next();
            string fact = _facts.NextKey();   // shuffled: all of them before any repeats
            foreach (Screen screen in Screen.AllScreens)
                _overlays.Add(new OverlayForm(screen, _photo, fact, _engine, Snooze, _random));
            foreach (OverlayForm overlay in _overlays) overlay.Show();

            _guard = new InputGuard(delegate
            {
                _engine.Activity(DateTime.UtcNow);
                Log.Write("input during break");
            });
        }

        void HideOverlays()
        {
            if (_guard != null)
            {
                _guard.Dispose();
                _guard = null;
            }
            foreach (OverlayForm overlay in _overlays)
            {
                overlay.Close();
                overlay.Dispose();
            }
            _overlays.Clear();
            if (_photo != null)
            {
                _photo.Dispose();
                _photo = null;
            }
        }

        void Snooze()
        {
            _engine.Snooze(DateTime.UtcNow);
        }

        void OnSessionSwitch(object sender, SessionSwitchEventArgs e)
        {
            if (e.Reason == SessionSwitchReason.SessionLock) _engine.Lock(DateTime.UtcNow);
            else if (e.Reason == SessionSwitchReason.SessionUnlock) _engine.Unlock(DateTime.UtcNow);
        }

        void OnPowerChanged(object sender, PowerModeChangedEventArgs e)
        {
            if (e.Mode == PowerModes.Suspend) _engine.Suspend(DateTime.UtcNow);
            else if (e.Mode == PowerModes.Resume) _engine.Resume(DateTime.UtcNow);
        }

        void OnDisplayChanged(object sender, EventArgs e)
        {
            if (_overlays.Count == 0) return;
            HideOverlays();
            ShowOverlays();
        }

        void RefreshTray()
        {
            // The hover tip says StandUp is active, never how long until the next break.
            // While breaks are paused or one is under way, it says that instead.
            string tip;
            switch (_engine.Phase)
            {
                case Phase.Break:
                    tip = "StandUp: " + L10n.T(_engine.IsLongBreak ? "tray.onLongBreak" : "tray.onBreak");
                    break;
                case Phase.Paused:
                    if (_engine.IsUserPaused)
                        tip = "StandUp: " + L10n.T("tray.pausedUntil", _engine.PausedUntil.ToLocalTime().ToString("t", L10n.Culture));
                    else
                        tip = "StandUp: " + L10n.T(_engine.IsPresenting ? "tray.pausedPresenting" : "tray.pausedLocked");
                    break;
                default:
                    tip = _engine.IsIdle ? "StandUp: " + L10n.T("tray.pausedIdle") : L10n.T("tray.active");
                    break;
            }

            // Pausing is for while you work; once paused, you can pick a new length or resume.
            _pauseItem.Enabled = _engine.Phase == Phase.Working || _engine.IsUserPaused;
            _resumeItem.Visible = _engine.IsUserPaused;

            if (tip.Length > 63) tip = tip.Substring(0, 63);
            if (_tray.Text != tip) _tray.Text = tip;
        }

        void PauseBreaks(int minutes)
        {
            if (_engine.PauseBreaks(TimeSpan.FromMinutes(minutes), DateTime.UtcNow))
                Log.Write("paused for " + minutes + " min");
            RefreshTray();
        }

        /// <summary>"Custom...": asks how many minutes, then pauses for that long.</summary>
        void PauseCustom()
        {
            if (_dialogOpen) return;
            _dialogOpen = true;
            try
            {
                using (var form = new PauseForm(_settings.CustomPauseMinutes))
                {
                    if (form.ShowDialog() != DialogResult.OK) return;
                    // Remember the length, so it's filled in next time.
                    _settings.CustomPauseMinutes = form.Minutes;
                    _settings.Save();
                    PauseBreaks(form.Minutes);
                }
            }
            finally
            {
                _dialogOpen = false;
            }
        }

        void ResumeBreaks()
        {
            _engine.ResumeBreaks(DateTime.UtcNow);
            Log.Write("resumed");
            RefreshTray();
        }

        void OpenSettings()
        {
            if (_dialogOpen) return;
            _dialogOpen = true;
            try
            {
                using (var gate = new PasscodeForm(_settings, L10n.T("passcode.settingsPrompt")))
                {
                    if (gate.ShowDialog() != DialogResult.OK) return;
                }

                // Changes save as they're made. A language change in Advanced settings reopens
                // Settings and Advanced settings in the new language.
                bool reopenAdvanced = false;
                DialogResult result;
                do
                {
                    using (var form = new SettingsForm(_settings, reopenAdvanced))
                    {
                        result = form.ShowDialog();
                        reopenAdvanced = form.LanguageChanged;
                        if (form.LanguageChanged) ApplyLanguage();
                    }
                } while (result == DialogResult.Retry);

                // The timer takes the new times once the window closes, so stepping through values
                // with the arrows can't start a break part-way.
                _engine.ApplyConfig(BuildConfig(), DateTime.UtcNow);
            }
            finally
            {
                _dialogOpen = false;
            }
        }

        void OpenHistory()
        {
            if (_dialogOpen) return;
            _dialogOpen = true;
            try
            {
                using (var form = new HistoryForm(_history)) form.ShowDialog();
            }
            finally
            {
                _dialogOpen = false;
            }
        }

        void TryExit()
        {
            if (_dialogOpen) return;
            _dialogOpen = true;
            try
            {
                using (var form = new PasscodeForm(_settings, L10n.T("passcode.closePrompt")))
                {
                    if (form.ShowDialog() == DialogResult.OK) Shutdown();
                }
            }
            finally
            {
                _dialogOpen = false;
            }
        }

        void Shutdown()
        {
            _timer.Stop();
            SystemEvents.SessionSwitch -= OnSessionSwitch;
            SystemEvents.PowerModeChanged -= OnPowerChanged;
            SystemEvents.DisplaySettingsChanged -= OnDisplayChanged;
            HideOverlays();
            _tray.Visible = false;
            _tray.Dispose();
            ExitThread();
        }
    }
}
