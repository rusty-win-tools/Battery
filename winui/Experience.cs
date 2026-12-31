using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Media;
using System.Text.Json;
using Windows.ApplicationModel.DataTransfer;
using Windows.System;

namespace RustyPreview;

public sealed partial class MainWindow
{
    private JsonElement _report;
    private int _reportVersion;
    private string Units => _report.GetProperty("unit").ToString();

    private static StackPanel Stack(params UIElement[] controls)
    {
        var panel = new StackPanel { Spacing = 10 };
        foreach (var item in controls) panel.Children.Add(item);
        return panel;
    }

    private static StackPanel Line(params UIElement[] controls)
    {
        var panel = Stack(controls);
        panel.Orientation = Orientation.Horizontal;
        return panel;
    }

    private static Grid Columns(params FrameworkElement[] items)
    {
        var grid = new Grid { ColumnSpacing = 12 };
        foreach (var item in items)
        {
            Grid.SetColumn(item, grid.ColumnDefinitions.Count);
            grid.ColumnDefinitions.Add(new ColumnDefinition());
            grid.Children.Add(item);
        }
        return grid;
    }

    private static TextBlock Body(string text) => new()
    {
        Text = text, TextWrapping = TextWrapping.Wrap, IsTextSelectionEnabled = true
    };

    private static ComboBox Choose(string title, params string[] options) => new()
    {
        Header = title, ItemsSource = options, SelectedIndex = 0, HorizontalAlignment = HorizontalAlignment.Stretch
    };

    private static double? Number(JsonElement e) => e.ValueKind == JsonValueKind.Number ? e.GetDouble() : null;
    private static string Format(JsonElement e, string suffix = "", string format = "N0") =>
        Number(e) is double value ? value.ToString(format) + suffix : "Not reported";
    private static string Percent(JsonElement value) => Format(value, "%", "N1");
    private static string Duration(JsonElement seconds) => Number(seconds) is double s
        ? $"{(long)s / 3600}h {(long)s / 60 % 60:D2}m {(long)s % 60:D2}s" : "Not reported";
    private static string Signed(JsonElement value, string unit) => Format(value, " " + unit, "+#,0;-#,0;0");

    private static Border Metric(string title, string value, string hint) =>
        Card(Stack(Caption(title), new TextBlock { FontSize = 23, Text = value, TextWrapping = TextWrapping.Wrap }, Body(hint)));

    private static ProgressBar Meter(string name, double level)
    {
        var bar = new ProgressBar { Value = Math.Clamp(level, 0, 100) };
        AutomationProperties.SetName(bar, name);
        return bar;
    }

    private string Trend(JsonElement trend) => trend.ValueKind == JsonValueKind.Null
        ? "Two comparable dated estimates are needed. Replacements and design changes restart the trend."
        : $"{trend.GetProperty("begin")} to {trend.GetProperty("end")}   •   {Signed(trend.GetProperty("delta"), Units)}   •   {Format(trend.GetProperty("percent"), "%", "+0.0;-0.0;0.0")} relative to the first full-charge estimate.";

    private void BuildPages()
    {
        var live = Stack(Body("Reading power status…"));
        var result = Stack(Card(Stack(Heading("How much can your battery still hold?"),
            Body("Generate a local Windows battery report, or open or drop one powercfg XML report or Battery JSON export. HTML reports aren’t supported."),
            Body("Generated XML stays in the preview’s private profile and is removed after parsing. No power settings change."))));
        var progress = new ProgressBar { IsIndeterminate = true, Visibility = Visibility.Collapsed };
        var message = Body("No report loaded.");
        var commands = Line();
        bool unsaved = false, stopping = false;
        var cancel = ActionButton("Cancel generation", async () =>
        {
            if (stopping) return;
            stopping = true;
            message.Text = "Stopping battery report generation…";
            await CallAsync(new { op = "cancel" });
        });
        cancel.Visibility = Visibility.Collapsed;
        Task<bool> Discard() => ConfirmAsync("Discard generated measurements?",
            "These measurements are only in memory. Export JSON first if you want to keep them.", "Discard");
        CanClosePreviewAsync = async () =>
        {
            bool busy = commands.Visibility == Visibility.Collapsed;
            if (busy) Notify(cancel.Visibility == Visibility.Visible ? "Cancel generation on Health or wait for completion." : "Wait for the report operation to finish before closing.");
            return !busy && (!unsaved || await Discard());
        };
        var save = ActionButton("Export JSON…", Export);
        ReceivePathsAsync = inputs => Load(false, inputs);
        save.IsEnabled = false;
        commands.Children.Add(ActionButton("Generate", () => Load(true), true));
        commands.Children.Add(ActionButton("Open…", () => Load(false)));
        commands.Children.Add(save);

        async Task ReadPower()
        {
            var data = await CallAsync(new { op = "status" });
            live.Children.Clear();
            var level = data.GetProperty("level");
            bool absent = data.GetProperty("installed").ValueKind == JsonValueKind.False;
            string label = absent ? "No battery detected" : Format(level, "%") + (data.GetProperty("charging").ValueKind == JsonValueKind.True ? "   •   Charging" : "");
            live.Children.Add(Heading($"{data.GetProperty("source")}    {label}"));
            if (Number(level) is double charge) live.Children.Add(Meter("Current charge on this PC", charge));
            var remaining = data.GetProperty("remaining");
            live.Children.Add(Body($"This PC at {DateTime.Now:t}   •   Energy saver: {data.GetProperty("saver")}" +
                (Number(remaining) != null ? $"   •   Windows estimate: {Duration(remaining)} left" : "")));
        }

        async Task Load(bool generate, string[]? inputs = null)
        {
            if (commands.Visibility != Visibility.Visible) throw new InvalidOperationException("Wait for the current report operation.");
            commands.IsHitTestVisible = false;
            commands.Visibility = Visibility.Collapsed;
            var old = message.Text;
            try
            {
                if (!generate && inputs is null)
                {
                    if (await OpenFileAsync(".xml", ".json") is not string path) return;
                    inputs = [path];
                }
                if (unsaved && !await Discard()) return;
                if (generate) GoTo(0);
                message.Text = generate ? "Asking Windows for a report…" : "Checking the report and matching readings…";
                progress.Visibility = Visibility.Visible;
                var data = await CallAsync(new { op = generate ? "generate" : "open", inputs });
                while (data.TryGetProperty("phase", out var phase))
                {
                    cancel.Visibility = Visibility.Visible;
                    if (!stopping) message.Text = phase.ToString();
                    await Task.Delay(250);
                    data = await CallAsync(new { op = "progress" });
                }
                if (data.TryGetProperty("cancelled", out _))
                {
                    message.Text = old;
                    Notify("Generation cancelled. The previous report is unchanged.");
                    return;
                }
                _report = data;
                _reportVersion++;
                unsaved = generate;
                string origin = generate ? "Generated on this PC" : Path.GetFileName(inputs?.FirstOrDefault()) ?? "Imported report";
                string? scan = data.GetProperty("scan").GetString();
                message.Text = origin + (scan is null ? "" : $"    •    Scanned {scan} local");
                save.IsEnabled = true;
                RenderHealth(result);
                GoTo(0);
            }
            catch
            {
                message.Text = old;
                throw;
            }
            finally
            {
                commands.IsHitTestVisible = true;
                commands.Visibility = Visibility.Visible;
                progress.Visibility = cancel.Visibility = Visibility.Collapsed;
                stopping = false;
            }
        }

        async Task Export()
        {
            if (commands.Visibility != Visibility.Visible) return;
            if (_report.ValueKind != JsonValueKind.Object) { Notify("Generate or open a report first."); return; }
            commands.Visibility = Visibility.Collapsed;
            try
            {
                string? path = await SaveFileAsync("Battery-report", ".json");
                if (path is null) return;
                bool replace = File.Exists(path);
                if (replace && new FileInfo(path).Length > 0 &&
                    !await ConfirmAsync("Replace this file?", $"Save the measurements and usage history over {path}?", "Replace")) return;
                await CallAsync(new { op = "export", path, replace });
                unsaved = false;
                Notify($"Saved {Path.GetFileName(path)}. Includes dates and usage, not the computer name or battery serial numbers.", InfoBarSeverity.Success);
            }
            finally { commands.Visibility = Visibility.Visible; }
        }

        var power = Card(Stack(live, ActionButton("Refresh current charge", ReadPower)));
        bool readPowerOnce = false;
        AddPage("Health", "\uE83F", new ScrollViewer { Content = Stack(power, message, progress, cancel, result) }, async () =>
        {
            if (readPowerOnce) return;
            readPowerOnce = true;
            await ReadPower();
        }, commands);
        async void Generate() => await GuardAsync(() => Load(true));
        AddAccelerator(VirtualKey.F5, VirtualKeyModifiers.None, Generate);
        AddAccelerator(VirtualKey.R, VirtualKeyModifiers.Control, Generate);
        AddAccelerator(VirtualKey.O, VirtualKeyModifiers.Control, async () => await GuardAsync(() => Load(false)));
        AddAccelerator(VirtualKey.E, VirtualKeyModifiers.Control, async () => await GuardAsync(Export));
        Root.AllowDrop = true;
        Root.DragOver += (_, args) =>
        {
            if (commands.Visibility == Visibility.Visible && args.DataView.Contains(StandardDataFormats.StorageItems))
                args.AcceptedOperation = DataPackageOperation.Copy;
        };
        Root.Drop += async (_, args) =>
        {
            if (!args.DataView.Contains(StandardDataFormats.StorageItems)) return;
            var deferral = args.GetDeferral();
            try
            {
                await GuardAsync(async () =>
                {
                    var items = await args.DataView.GetStorageItemsAsync();
                    await Load(false, items.Select(item => item.Path).ToArray());
                });
            }
            finally { deferral.Complete(); }
        };

        var range = Choose("History relative to latest period", "All periods", "Last 365 days", "Last 90 days", "Last 30 days");
        var mix = Choose("Compare", "Full charge", "Active hours • AC vs battery", "Standby hours • AC vs battery");
        (double? Primary, double? Secondary) PlotPeriod(JsonElement row)
        {
            if (mix.SelectedIndex == 0) return (Number(row.GetProperty("period").GetProperty("full")), null);
            var hours = row.GetProperty(mix.SelectedIndex == 1 ? "active_hours" : "standby_hours");
            return hours.ValueKind == JsonValueKind.Array ? (Number(hours[0]), Number(hours[1])) : (null, null);
        }
        AddReportPage("Capacity", "\uE9D2", Columns(range, mix),
            offset => new { op = "periods", days = new[] { 0, 365, 90, 30 }[range.SelectedIndex], offset },
            row =>
            {
                var p = row.GetProperty("period");
                var (ac, dc) = PlotPeriod(row);
                string value = mix.SelectedIndex == 0 ? Format(p.GetProperty("full"), $" {Units}") :
                    ac.HasValue ? $"{ac:N1} h AC  /  {dc:N1} h battery" : "Incomplete durations";
                return $"{p.GetProperty("date")}    •    {value}";
            }, PeriodDetail, "No capacity history. Try a report covering more days.", data => mix.SelectedIndex == 0 ? Trend(data.GetProperty("trend")) :
                "Hours per period • Solid: AC. Light: battery. Both durations required. AC does not mean charging.", PlotPeriod,
                reset: () => range.SelectedIndex = mix.SelectedIndex = 0);

        var mode = Choose("Show", "Power sessions", "Intervals");
        var source = Choose("Power", "All", "AC gain", "All AC", "Battery", "Unknown");
        var order = Choose("Order", "Newest first", "Longest first", "Largest losses", "Largest gains");
        var query = new TextBox { Header = "Find", PlaceholderText = "Date or state" };
        AddAccelerator(VirtualKey.F, VirtualKeyModifiers.Control, () =>
        {
            if (_report.ValueKind != JsonValueKind.Object) return;
            if (hostIndex != 2) GoTo(2);
            query.Focus(FocusState.Keyboard);
            query.SelectAll();
        });
        AddReportPage("Sessions", "\uE945", Columns(mode, source, order, query),
            offset => new
            {
                op = "sessions", offset, grouped = mode.SelectedIndex == 0,
                power = new[] { "all", "gain", "ac", "battery", "unknown" }[source.SelectedIndex],
                order = new[] { "recent", "duration", "loss", "gain" }[order.SelectedIndex], query = query.Text
            },
            row => $"{row.GetProperty("begin")}   •   {row.GetProperty("power")}   •   {Signed(row.GetProperty("delta"), Units)}",
            SessionDetail, "No matching sessions. Clear filters or try a report with adjacent readings no more than 24 hours apart.",
            _ => "Sessions join adjacent readings on the same source, including across activity changes. AC is not proof of charging.",
            reset: () => { mode.SelectedIndex = source.SelectedIndex = order.SelectedIndex = 0; query.Text = ""; });

        static (Grid controls, Slider slider) Hours(string title, int min, int max, int initial)
        {
            var slider = new Slider { Minimum = min, Maximum = max, StepFrequency = 1, Value = initial, Header = $"{title}   {initial:D2}:00" };
            var value = new NumberBox { Minimum = min, Maximum = max, Value = initial, SmallChange = 1, Width = 90,
                VerticalAlignment = VerticalAlignment.Bottom, SpinButtonPlacementMode = NumberBoxSpinButtonPlacementMode.Compact };
            AutomationProperties.SetName(value, $"{title}, hour");
            slider.ValueChanged += (_, args) =>
            {
                slider.Header = $"{title}   {(int)args.NewValue:D2}:00";
                value.Value = args.NewValue;
            };
            value.ValueChanged += (_, args) =>
            {
                slider.Value = double.IsNaN(args.NewValue) ? slider.Value : Math.Clamp(Math.Round(args.NewValue), min, max);
                value.Value = slider.Value;
            };
            return (Row(new Grid(), slider, value), slider);
        }
        var from = Hours("Night starts (local)", 17, 23, 21);
        var to = Hours("Until next morning", 1, 12, 8);
        AddReportPage("Overnight", "\uE708", Columns(from.controls, to.controls),
            offset => new { op = "nights", from = (int)from.slider.Value, to = (int)to.slider.Value, offset },
            row => $"{row.GetProperty("date")}   •   {Format(row.GetProperty("rate"), $" {Units}/h", "N1")}   •   {Duration(row.GetProperty("seconds"))}",
            NightDetail, "No measured intervals inside these hours. Widen the window or try a report after an unplugged night.",
            _ => "Complete, non-overlapping unplugged intervals only. Bars show positive net loss per observed hour. Negative loss indicates a gain.",
            row => (Math.Max(0, row.GetProperty("rate").GetDouble()), null), 30,
            () => { from.slider.Value = 21; to.slider.Value = 8; });

        var coverage = Body("");
        AddPage("Report guide", "\uE946", new ScrollViewer { Content = Stack(
            Card(Stack(Heading("Evidence coverage"), coverage)),
            Card(Stack(Heading("Reading the measurements"), Body("Windows may aggregate periods of different lengths. Capacity changes use the most recent comparable span and restart after replacement or a design-capacity change. Active and standby time include both power sources."))),
            Card(Stack(Heading("Missing readings"), Body("Reports need dated observations from one PC. Missing local times, source changes and intervals longer than a day can leave gaps. Overnight coverage includes active use; the chart is not a sleep measurement."))),
            Card(Stack(Heading("Private report data"), Body("Choose Windows XML or a Battery JSON export up to 24 MiB. Generated XML is removed after parsing. JSON retains manufacturer, chemistry, dates and activity, but omits computer and serial numbers."))),
            Caption("Ctrl+O open   •   F5 or Ctrl+R generate   •   Ctrl+E export JSON   •   Ctrl+F find sessions   •   Ctrl+1–5 switch views"))
        }, () =>
        {
            coverage.Text = _report.ValueKind != JsonValueKind.Object ? "Open or generate a report on Health to check its coverage." :
                $"{_report.GetProperty("packs").GetArrayLength()} packs   •   {_report.GetProperty("periods")} periods   •   {_report.GetProperty("intervals")} intervals   •   {_report.GetProperty("drains")} energy drains\n" +
                $"{_report.GetProperty("skipped")} skipped rows   •   {_report.GetProperty("gaps")} long or invalid intervals" +
                (_report.GetProperty("fallback").GetBoolean() ? "\nUsing EnergyDrains in place of unmeasurable battery intervals." : "") +
                (Units == "units" ? "\nRelative units may not represent mWh. Compare only like-for-like readings." : "");
            return Task.CompletedTask;
        });
    }

    private void RenderHealth(StackPanel result)
    {
        result.Children.Clear();
        var data = _report;
        var trend = data.GetProperty("trend");
        var ac = data.GetProperty("measured").GetInt32();
        result.Children.Add(Columns(Metric("Capacity health", Percent(data.GetProperty("health")), "Full charge ÷ design"),
            Metric("Change", trend.ValueKind == JsonValueKind.Null ? "N/A" : Signed(trend.GetProperty("delta"), Units), "Latest comparable span"),
            Metric("AC sessions gaining charge", ac > 0 ? $"{data.GetProperty("gains")} of {ac}" : "N/A", "Measured AC sessions")));
        result.Children.Add(Body(Trend(trend)));
        int index = 0;
        foreach (var row in data.GetProperty("packs").EnumerateArray())
        {
            var pack = row.GetProperty("pack");
            var health = row.GetProperty("health");
            string suffix = pack.GetProperty("relative").GetBoolean() ? " units" : " mWh";
            var panel = Stack(Heading($"Pack {++index}    •    {Percent(health)}"),
                Body($"{pack.GetProperty("maker")}   {pack.GetProperty("chemistry")}"));
            if (Number(health) is double level) panel.Children.Add(Meter($"Pack {index} health", level));
            panel.Children.Add(Body($"Full charge {Format(pack.GetProperty("full"), suffix)}   •   Design {Format(pack.GetProperty("design"), suffix)}   •   Cycles {Format(pack.GetProperty("cycles"))}"));
            result.Children.Add(Card(panel));
        }
        if (index == 0) result.Children.Add(Body("No installed packs listed. Historical readings may describe an earlier pack."));
        result.Children.Add(Body("Capacity health is not current charge. Gauge estimates may exceed 100%. Missing values or incompatible relative units prevent a combined estimate."));
        var samples = data.GetProperty("charge").EnumerateArray().Reverse().ToArray();
        if (samples.Length > 0)
        {
            var bars = new Grid { Height = 78, ColumnSpacing = 2 };
            foreach (var reading in samples)
            {
                var level = reading.GetProperty("percent");
                var column = new Border
                {
                    Height = Math.Clamp(Number(level) ?? 0, 0, 100) * .78,
                    Background = (Brush)Application.Current.Resources["PreviewAccent"], VerticalAlignment = VerticalAlignment.Bottom
                };
                string text = $"{reading.GetProperty("when")}   •   {reading.GetProperty("state")}   •   {Percent(level)}";
                ToolTipService.SetToolTip(column, text);
                AutomationProperties.SetName(column, text);
                Grid.SetColumn(column, bars.ColumnDefinitions.Count);
                bars.ColumnDefinitions.Add(new ColumnDefinition());
                bars.Children.Add(column);
            }
            result.Children.Add(Card(Stack(Heading("Recent charge levels"), bars,
                Body($"Last {samples.Length} readings, equally spaced; 0–100% of full. Gaps indicate missing or zero readings."))));
        }
        result.Children.Add(Card(Stack(Heading("Report coverage"),
            Body($"{data.GetProperty("periods")} periods   •   {data.GetProperty("samples")} readings   •   {data.GetProperty("sessions")} sessions\nSkipped records {data.GetProperty("skipped")}   •   Missing or invalid intervals {data.GetProperty("gaps")}"),
            Body(data.GetProperty("fallback").GetBoolean() ? "Using EnergyDrains because recent usage lacks measurable unplugged intervals." : "Times use report-local readings unless marked UTC. No values are interpolated."),
            Body("Export to keep measurements before switching reports. JSON includes manufacturer, chemistry, dates and usage."))));
    }

    private void AddReportPage(string title, string glyph, FrameworkElement options, Func<int, object> request,
        Func<JsonElement, string> label, Func<JsonElement, StackPanel> detail, string empty, Func<JsonElement, string> hint,
        Func<JsonElement, (double? Primary, double? Secondary)>? chartValue = null, int chartLimit = 60, Action? reset = null)
    {
        var list = new ListView();
        AutomationProperties.SetName(list, title);
        var selected = new ScrollViewer();
        var panes = Columns(list, selected);
        panes.ColumnDefinitions[0].Width = new GridLength(1.25, GridUnitType.Star);
        var count = Caption("");
        var info = Body("");
        var prev = new Button { Content = "Previous", IsEnabled = false };
        var next = new Button { Content = "Next", IsEnabled = false };
        var loading = new ProgressBar { IsIndeterminate = true, Visibility = Visibility.Collapsed };
        var missing = Card(Stack(Heading("Start with a battery report"), Body("Generate or open one on the Health page."),
            ActionButton("Go to Health", () => { GoTo(0); return Task.CompletedTask; })));
        missing.VerticalAlignment = VerticalAlignment.Top;
        int offset = 0, generation = 0;
        JsonElement[] rows = [];
        var content = new Grid { RowSpacing = 12 };
        var chart = new Grid { Height = 56, ColumnSpacing = 3 };
        var chartNote = Caption("");
        var plot = Stack(chart, chartNote);
        plot.Visibility = Visibility.Collapsed;
        var actions = Line(ActionButton("Apply filters", () => Load(0), true), prev, next, count);
        bool resetting = false;
        if (reset != null)
            actions.Children.Add(ActionButton("Reset", async () =>
            {
                resetting = true;
                try { reset(); }
                finally { resetting = false; }
                await Load(0);
            }));
        var header = Stack(options, actions, loading, info, plot);
        content.RowDefinitions.Add(new RowDefinition { Height = GridLength.Auto });
        content.RowDefinitions.Add(new RowDefinition());
        Grid.SetRow(panes, 1);
        content.Children.Add(header);
        content.Children.Add(panes);
        var surface = new Grid();
        surface.Children.Add(missing);
        surface.Children.Add(content);
        async Task Load(int start)
        {
            int version = ++generation, report = _reportVersion;
            bool ready = _report.ValueKind == JsonValueKind.Object;
            content.Visibility = ShowIf(ready);
            missing.Visibility = ShowIf(!ready);
            if (!ready) return;
            loading.Visibility = Visibility.Visible;
            try
            {
                var data = await CallAsync(request(start));
                if (version != generation || report != _reportVersion) return;
                int total = data.GetProperty("total").GetInt32();
                if (start > 0 && start >= total) { await Load(0); return; }
                offset = start;
                rows = data.GetProperty("rows").EnumerateArray().ToArray();
                selected.Content = null;
                list.Items.Clear();
                foreach (var row in rows) list.Items.Add(label(row));
                if (rows.Length > 0) list.SelectedIndex = 0;
                plot.Visibility = ShowIf(chartValue != null && rows.Length > 0);
                if (chartValue != null && rows.Length > 0)
                {
                    chart.Children.Clear();
                    chart.ColumnDefinitions.Clear();
                    int n = Math.Min(chartLimit, rows.Length);
                    var readings = rows.Take(n).Select(chartValue).ToArray();
                    double peak = Math.Max(.001, readings.Max(v => (v.Primary ?? 0) + (v.Secondary ?? 0)));
                    for (int i = n - 1; i >= 0; i--)
                    {
                        int index = i;
                        var (primary, secondary) = readings[i];
                        var segments = Stack();
                        segments.Spacing = 0;
                        void Segment(double value, double opacity) => segments.Children.Add(new Border
                        {
                            Background = (Brush)Application.Current.Resources["PreviewAccent"],
                            Height = 52 * value / peak, Opacity = opacity
                        });
                        if (secondary.HasValue) Segment(secondary.Value, .45);
                        if (primary is double value && value + (secondary ?? 0) > 0) Segment(value, 1);
                        else Segment(peak / 24, primary == null ? .2 : 1);
                        var bar = new Button
                        {
                            Content = segments, HorizontalContentAlignment = HorizontalAlignment.Stretch,
                            Padding = new Thickness(0), MinWidth = 0, MinHeight = 3, MaxWidth = 64,
                            VerticalAlignment = VerticalAlignment.Bottom, HorizontalAlignment = HorizontalAlignment.Stretch
                        };
                        string description = label(rows[i]);
                        ToolTipService.SetToolTip(bar, description);
                        AutomationProperties.SetName(bar, description);
                        bar.Click += (_, _) => { list.SelectedIndex = index; list.ScrollIntoView(list.SelectedItem); };
                        Grid.SetColumn(bar, chart.ColumnDefinitions.Count);
                        chart.ColumnDefinitions.Add(new ColumnDefinition());
                        chart.Children.Add(bar);
                    }
                    chartNote.Text = $"First {n} on this page, oldest first. Scaled to peak. Faint dots indicate missing values. Select a column for details.";
                }
                prev.IsEnabled = offset > 0;
                next.IsEnabled = offset + rows.Length < total;
                count.Text = rows.Length > 0 ? $"{offset + 1}–{offset + rows.Length} of {total}" : "0 matches";
                info.Text = rows.Length == 0 ? empty : hint(data);
            }
            finally { if (generation == version) loading.Visibility = Visibility.Collapsed; }
        }
        prev.Click += async (_, _) => await GuardAsync(() => Load(Math.Max(offset - 100, 0)));
        next.Click += async (_, _) => await GuardAsync(() => Load(offset + 100));
        if (options is Grid selectors)
        {
            foreach (var box in selectors.Children.OfType<ComboBox>())
                box.SelectionChanged += async (_, _) => { if (!resetting && box.SelectedIndex >= 0) await GuardAsync(() => Load(0)); };
            foreach (var box in selectors.Children.OfType<TextBox>())
                box.KeyDown += async (_, e) =>
                {
                    if (e.Key == VirtualKey.Escape) box.Text = "";
                    if (e.Key is VirtualKey.Enter or VirtualKey.Escape) await GuardAsync(() => Load(0));
                };
        }
        list.SelectionChanged += (_, _) =>
        {
            int i = list.SelectedIndex;
            if (i < 0 || i >= rows.Length) return;
            selected.Content = Card(detail(rows[i]));
            selected.ChangeView(null, 0, null);
        };
        AddPage(title, glyph, surface, () => Load(0));
    }

    private StackPanel PeriodDetail(JsonElement row)
    {
        var p = row.GetProperty("period");
        var health = row.GetProperty("health");
        string end = p.GetProperty("end").GetString() is string date ? $" to {date}" : "";
        var panel = Stack(Heading($"{p.GetProperty("date")}{end}"),
            Body($"Full    {Format(p.GetProperty("full"), " " + Units)}\nDesign    {Format(p.GetProperty("design"), " " + Units)}\nCycles    {Format(p.GetProperty("cycles"))}\nHealth    {Percent(health)}"));
        if (Number(health) is double level) panel.Children.Add(Meter("Capacity health", level));
        if (p.GetProperty("changed").GetBoolean()) panel.Children.Add(Body("Battery replacement reported."));
        foreach (string key in new[] { "active", "standby" })
        {
            var times = p.GetProperty(key);
            var share = row.GetProperty(key + "_share");
            panel.Children.Add(Heading(key == "active" ? "Active use" : "Connected standby"));
            panel.Children.Add(Body($"AC    {Duration(times.GetProperty("ac"))}\nBattery    {Duration(times.GetProperty("dc"))}\nAC share    {Percent(share)}"));
            if (Number(share) is double n) panel.Children.Add(Meter("Time on AC", n));
        }
        return panel;
    }

    private void Intervals(StackPanel panel, JsonElement row)
    {
        int count = row.GetProperty("count").GetInt32();
        int report = _reportVersion, start = 0;
        var ids = row.GetProperty("ids").EnumerateArray().Select(i => i.GetInt32()).ToArray();
        var title = Heading("");
        var parts = new ListView { MaxHeight = 255 };
        var endpoints = Body("");
        JsonElement[] current = [];
        parts.SelectionChanged += (_, _) =>
        {
            if (parts.SelectedIndex < 0 || parts.SelectedIndex >= current.Length) return;
            var item = current[parts.SelectedIndex];
            endpoints.Text = $"{item.GetProperty("power")}   •   {item.GetProperty("state")}\n" +
                $"{item.GetProperty("begin")}   •   {Format(item.GetProperty("before"), " " + Units)}   •   {Percent(item.GetProperty("from_pct"))}\n" +
                $"{item.GetProperty("end")}   •   {Format(item.GetProperty("after"), " " + Units)}   •   {Percent(item.GetProperty("to_pct"))}\n" +
                $"Average change   {Format(item.GetProperty("rate"), $" {Units}/h", "+0.0;-0.0;0.0")}";
        };
        AutomationProperties.SetName(parts, "Constituent intervals");
        var previous = new Button { Content = "Previous" };
        var next = new Button { Content = "Next" };
        void Show(JsonElement page)
        {
            current = page.EnumerateArray().ToArray();
            parts.ItemsSource = current.Select(item =>
                $"{item.GetProperty("begin")} – {item.GetProperty("end")}\n{item.GetProperty("state")}   •   {Duration(item.GetProperty("seconds"))}   •   {Signed(item.GetProperty("delta"), Units)}").ToArray();
            if (current.Length > 0) parts.SelectedIndex = 0;
            title.Text = $"Intervals {start + 1}–{start + page.GetArrayLength()} of {count}";
            previous.IsEnabled = start > 0;
            next.IsEnabled = start + page.GetArrayLength() < count;
        }
        async Task Load(int from)
        {
            if (report != _reportVersion) return;
            var page = await CallAsync(new { op = "parts", ids = ids.Skip(from).Take(32).ToArray() });
            if (report != _reportVersion) return;
            start = from;
            Show(page);
        }
        previous.Click += async (_, _) => await GuardAsync(() => Load(Math.Max(0, start - 32)));
        next.Click += async (_, _) => await GuardAsync(() => Load(start + 32));
        Show(row.GetProperty("parts"));
        panel.Children.Add(title);
        panel.Children.Add(parts);
        panel.Children.Add(endpoints);
        if (count > 32) panel.Children.Add(Line(previous, next));
    }

    private StackPanel SessionDetail(JsonElement row)
    {
        var panel = Stack(Heading(row.GetProperty("power").ToString()),
            Body($"{row.GetProperty("begin")} – {row.GetProperty("end")}\nElapsed    {Duration(row.GetProperty("seconds"))}\nNet change    {Signed(row.GetProperty("delta"), Units)}"),
            Body($"State at start   {row.GetProperty("state")}\nAverage change   {Format(row.GetProperty("rate"), $" {Units}/h", "+0.0;-0.0;0.0")}"),
            Body($"Before    {Format(row.GetProperty("before"), " " + Units)}   •   {Percent(row.GetProperty("from_pct"))}\nAfter    {Format(row.GetProperty("after"), " " + Units)}   •   {Percent(row.GetProperty("to_pct"))}"));
        Intervals(panel, row);
        return panel;
    }

    private StackPanel NightDetail(JsonElement row)
    {
        var panel = Stack(Heading($"Night of {row.GetProperty("date")}"),
            Body($"Observed    {Duration(row.GetProperty("seconds"))}\nNet loss    {Format(row.GetProperty("loss"), " " + Units)}\nPer hour    {Format(row.GetProperty("rate"), $" {Units}/h", "N1")}\nPercentage points lost    {Format(row.GetProperty("points"), "", "N1")}\nOverlapping intervals skipped    {row.GetProperty("overlaps")}"),
            Body("This includes active use; Windows does not establish what caused the drain."));
        Intervals(panel, row);
        return panel;
    }
}