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

    private static TextBlock Note(string text)
    {
        var note = Caption(text);
        note.TextWrapping = TextWrapping.Wrap;
        note.TextTrimming = TextTrimming.None;
        note.IsTextSelectionEnabled = true;
        return note;
    }

    private static TextBlock Reading(string value, bool numeric = false, bool muted = false)
    {
        var text = RustyUi.Cell(value, numeric, muted);
        text.TextWrapping = TextWrapping.Wrap;
        text.TextTrimming = TextTrimming.None;
        return text;
    }

    private static StackPanel Facts(params (string Label, string Value)[] rows)
    {
        var table = new StackPanel { Spacing = 6 };
        foreach (var (label, value) in rows)
        {
            var field = Reading(value, true);
            field.IsTextSelectionEnabled = true;
            table.Children.Add(RustyUi.Cells((Reading(label, muted: true), 1), (field, 1.3)));
        }
        return table;
    }

    private sealed record Column(string Title, double Weight, Func<JsonElement, string> Format, bool Numeric = true);

    private static Grid ReportRow(Column[] columns, JsonElement? row = null)
    {
        var line = RustyUi.Cells(columns.Select(c => ((FrameworkElement)Reading(
            row is JsonElement item ? c.Format(item) : c.Title, c.Numeric, !row.HasValue), c.Weight)).ToArray());
        if (!row.HasValue) line.Margin = new Thickness(12, 0, 14, 0);
        return line;
    }

    private static ListView ReportList(string name, double height)
    {
        var list = new ListView { MaxHeight = height, ItemContainerStyle = StyleFor("ResultItem") };
        AutomationProperties.SetName(list, name);
        return list;
    }

    private static string Describe(Column[] columns, JsonElement row) =>
        string.Join("   •   ", columns.Select(c => $"{c.Title}: {c.Format(row)}"));

    private static void Populate(ListView list, Column[] columns, JsonElement[] rows)
    {
        list.Items.Clear();
        foreach (var row in rows)
        {
            var item = new ListViewItem { Content = ReportRow(columns, row) };
            AutomationProperties.SetName(item, Describe(columns, row));
            list.Items.Add(item);
        }
        if (rows.Length > 0) list.SelectedIndex = 0;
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
        var result = Stack(RustyUi.Empty("\uE9D2", "Check capacity and wear",
            "Generate a Windows battery report, or open or drop a powercfg XML report or Battery JSON export. HTML isn’t supported."),
            Note("Windows generates the report locally. The XML is removed after parsing and no power settings change."));
        var progress = new ProgressBar { IsIndeterminate = true, Visibility = Visibility.Collapsed };
        var message = Note("");
        message.Visibility = Visibility.Collapsed;
        var health = new ScrollViewer();
        var commands = RustyUi.Toolbar();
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
            string label = absent ? "No battery detected" : Format(level, "%") +
                (data.GetProperty("charging").ValueKind == JsonValueKind.True ? " · Charging" : "");
            live.Children.Add(RustyUi.Toolbar(Heading(label), RustyUi.Badge(data.GetProperty("source").ToString())));
            if (Number(level) is double charge) live.Children.Add(Meter("Current charge on this PC", charge));
            var remaining = data.GetProperty("remaining");
            live.Children.Add(Note($"This PC at {DateTime.Now:t}   •   Energy saver: {data.GetProperty("saver")}" +
                (Number(remaining) != null ? $"   •   Windows estimates {Duration(remaining)} left" : "")));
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
                health.ChangeView(null, 0, null);
                message.Text = generate ? "Asking Windows for a report…" : "Checking the report and matching readings…";
                progress.Visibility = message.Visibility = Visibility.Visible;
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
                message.Visibility = ShowIf(message.Text.Length > 0);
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

        var refresh = IconButton("\uE72C", "Refresh current charge on this PC");
        refresh.Click += async (_, _) => await GuardAsync(ReadPower);
        var power = Card(Row(new FontIcon { Glyph = "\uE83F", FontSize = 22 }, live, refresh));
        health.Content = Stack(power, message, progress, cancel, result);
        bool readPowerOnce = false;
        AddPage("Health", "\uE83F", health, async () =>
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

        var range = Choose("From latest period", "All periods", "Last 365 days", "Last 90 days", "Last 30 days");
        var mix = Choose("Compare", "Full charge", "Active hours • AC vs battery", "Standby hours • AC vs battery");
        (double? Primary, double? Secondary) PlotPeriod(JsonElement row)
        {
            if (mix.SelectedIndex == 0) return (Number(row.GetProperty("period").GetProperty("full")), null);
            var hours = row.GetProperty(mix.SelectedIndex == 1 ? "active_hours" : "standby_hours");
            return hours.ValueKind == JsonValueKind.Array ? (Number(hours[0]), Number(hours[1])) : (null, null);
        }
        AddReportPage("Capacity", "\uE9D2", RustyUi.Tiles(new[] { range, mix }, 250, 2),
            offset => new { op = "periods", days = new[] { 0, 365, 90, 30 }[range.SelectedIndex], offset },
            () => [
                new("Period", 1.1, row => row.GetProperty("period").GetProperty("date").ToString(), false),
                mix.SelectedIndex == 0
                    ? new("Full charge", 1.25, row => Format(row.GetProperty("period").GetProperty("full"), $" {Units}"))
                    : new("On AC", 1, row => PlotPeriod(row).Primary is double hours ? $"{hours:N1} h" : "Incomplete"),
                mix.SelectedIndex == 0
                    ? new("Health", .85, row => Percent(row.GetProperty("health")))
                    : new("On battery", 1, row => PlotPeriod(row).Secondary is double hours ? $"{hours:N1} h" : "Incomplete")
            ], PeriodDetail, "No capacity history. Try a report covering more days.", data => mix.SelectedIndex == 0 ? Trend(data.GetProperty("trend")) :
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
        AddReportPage("Sessions", "\uE945", RustyUi.Tiles(new FrameworkElement[] { mode, source, order, query }, 170, 4),
            offset => new
            {
                op = "sessions", offset, grouped = mode.SelectedIndex == 0,
                power = new[] { "all", "gain", "ac", "battery", "unknown" }[source.SelectedIndex],
                order = new[] { "recent", "duration", "loss", "gain" }[order.SelectedIndex], query = query.Text
            },
            () => [
                new("Started", 1.7, row => row.GetProperty("begin").ToString(), false),
                new("Power", 1, row => row.GetProperty("power").ToString(), false),
                new("Change", 1.25, row => Signed(row.GetProperty("delta"), Units))
            ],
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
        AddReportPage("Overnight", "\uE708", RustyUi.Pair(from.controls, to.controls, 620),
            offset => new { op = "nights", from = (int)from.slider.Value, to = (int)to.slider.Value, offset },
            () => [
                new("Night", 1, row => row.GetProperty("date").ToString(), false),
                new("Loss / hour", 1.25, row => Format(row.GetProperty("rate"), $" {Units}/h", "N1")),
                new("Observed", 1.1, row => Duration(row.GetProperty("seconds")))
            ],
            NightDetail, "No measured intervals inside these hours. Widen the window or try a report after an unplugged night.",
            _ => "Complete, non-overlapping unplugged intervals only. Bars show positive net loss per observed hour. Negative loss indicates a gain.",
            row => (Math.Max(0, row.GetProperty("rate").GetDouble()), null), 30,
            () => { from.slider.Value = 21; to.slider.Value = 8; });

        var coverage = Stack();
        AddPage("Report guide", "\uE946", new ScrollViewer { Content = Stack(
            coverage,
            RustyUi.Pair(
                Card(Stack(Heading("Reading the measurements"), Body("Windows may aggregate periods of different lengths. Capacity changes use the most recent comparable span and restart after replacement or a design-capacity change. Active and standby time include both power sources."),
                    Heading("Missing readings"), Body("Missing local times, source changes and intervals longer than a day can leave gaps. Overnight coverage includes active use; the chart is not a sleep measurement."))),
                Card(Stack(Heading("Private report data"), Body("Choose Windows XML or a Battery JSON export up to 24 MiB. Generated XML is removed after parsing. JSON retains manufacturer, chemistry, dates and activity, but omits computer and serial numbers."),
                    Heading("Keyboard shortcuts"), Facts(("Open", "Ctrl+O"), ("Generate", "F5 or Ctrl+R"),
                        ("Export JSON", "Ctrl+E"), ("Find sessions", "Ctrl+F"), ("Switch views", "Ctrl+1–5")))), 670))
        }, () =>
        {
            coverage.Children.Clear();
            coverage.Children.Add(_report.ValueKind == JsonValueKind.Object ? ReportCoverage() :
                RustyUi.Empty("\uE9F9", "No report to inspect", "Open or generate a report on Health to check its coverage."));
            return Task.CompletedTask;
        });
    }

    private Border ReportCoverage()
    {
        string Count(string name) => _report.GetProperty(name).GetInt32().ToString("N0");
        var panel = Stack(Heading("Report coverage"), RustyUi.Pair(
            Facts(("Packs", $"{_report.GetProperty("packs").GetArrayLength():N0}"), ("Periods", Count("periods")),
                ("Readings", Count("samples")), ("Sessions", Count("sessions"))),
            Facts(("Intervals", Count("intervals")), ("Energy drains", Count("drains")),
                ("Skipped records", Count("skipped")), ("Long or invalid gaps", Count("gaps"))), 570),
            Note(_report.GetProperty("fallback").GetBoolean()
                ? "Using EnergyDrains because recent usage lacks measurable unplugged intervals."
                : "Times use report-local readings unless marked UTC. No values are interpolated."));
        if (Units == "units") panel.Children.Add(Note("Relative units may not represent mWh. Compare only like-for-like readings."));
        return Card(panel);
    }

    private void RenderHealth(StackPanel result)
    {
        result.Children.Clear();
        var data = _report;
        var trend = data.GetProperty("trend");
        var ac = data.GetProperty("measured").GetInt32();
        result.Children.Add(RustyUi.Tiles(new[]
        {
            RustyUi.Metric("Capacity health", Percent(data.GetProperty("health")), "Full charge ÷ design"),
            RustyUi.Metric("Capacity change", trend.ValueKind == JsonValueKind.Null ? "N/A" : Signed(trend.GetProperty("delta"), Units), "Latest comparable span"),
            RustyUi.Metric("AC sessions with gain", ac > 0 ? $"{data.GetProperty("gains")} of {ac}" : "N/A", "Across measured AC sessions")
        }, 190, 3));
        result.Children.Add(Note(Trend(trend)));
        var packs = new List<FrameworkElement>();
        int index = 0;
        foreach (var row in data.GetProperty("packs").EnumerateArray())
        {
            var pack = row.GetProperty("pack");
            var health = row.GetProperty("health");
            string suffix = pack.GetProperty("relative").GetBoolean() ? " units" : " mWh";
            var panel = Stack(RustyUi.Toolbar(Heading($"Pack {++index}"), RustyUi.Badge(Percent(health))),
                Body($"{pack.GetProperty("maker")}   {pack.GetProperty("chemistry")}"));
            if (Number(health) is double level) panel.Children.Add(Meter($"Pack {index} health", level));
            panel.Children.Add(Facts(("Full charge", Format(pack.GetProperty("full"), suffix)),
                ("Design", Format(pack.GetProperty("design"), suffix)), ("Cycles", Format(pack.GetProperty("cycles")))));
            packs.Add(Card(panel));
        }
        if (index == 0) packs.Add(RustyUi.Empty("\uE83F", "No installed packs listed", "Historical readings may describe an earlier pack."));
        var samples = data.GetProperty("charge").EnumerateArray().Reverse().ToArray();
        if (samples.Length > 0)
        {
            var bars = new Grid { Height = 90, ColumnSpacing = 2 };
            foreach (var reading in samples)
            {
                var level = reading.GetProperty("percent");
                var column = new Border
                {
                    Height = Math.Clamp(Number(level) ?? 0, 0, 100) * .9, CornerRadius = new(2, 2, 0, 0),
                    Background = (Brush)Application.Current.Resources["PreviewAccent"], VerticalAlignment = VerticalAlignment.Bottom
                };
                string text = $"{reading.GetProperty("when")}   •   {reading.GetProperty("state")}   •   {Percent(level)}";
                ToolTipService.SetToolTip(column, text);
                AutomationProperties.SetName(column, text);
                Grid.SetColumn(column, bars.ColumnDefinitions.Count);
                bars.ColumnDefinitions.Add(new ColumnDefinition());
                bars.Children.Add(column);
            }
            var history = Card(Stack(Heading("Recent charge levels"), bars,
                RustyUi.Cells((Reading(samples[0].GetProperty("when").ToString(), muted: true), 1),
                    (Reading(samples[^1].GetProperty("when").ToString(), true, true), 1)),
                Note($"Last {samples.Length} readings, equally spaced; 0–100% of full. Gaps indicate missing or zero readings.")));
            if (packs.Count == 1) result.Children.Add(RustyUi.Pair(packs[0], history, 700, .8));
            else
            {
                result.Children.Add(RustyUi.Tiles(packs, 290, 3));
                result.Children.Add(history);
            }
        }
        else result.Children.Add(RustyUi.Tiles(packs, 290, 3));
        result.Children.Add(Note("Capacity health is not current charge. Estimates may exceed 100%. Missing values or incompatible relative units prevent a combined estimate."));
        result.Children.Add(ReportCoverage());
        result.Children.Add(Note("Export to keep measurements before switching reports. JSON includes manufacturer, chemistry, dates and usage."));
    }

    private void AddReportPage(string title, string glyph, FrameworkElement options, Func<int, object> request,
        Func<Column[]> getColumns, Func<JsonElement, StackPanel> detail, string empty, Func<JsonElement, string> hint,
        Func<JsonElement, (double? Primary, double? Secondary)>? chartValue = null, int chartLimit = 60, Action? reset = null)
    {
        var list = ReportList(title, 360);
        var labels = new Border();
        var selected = new ScrollViewer();
        var panes = RustyUi.Pair(Card(Stack(labels, list)), selected, 810, 1.25);
        var count = Note("");
        var info = Note("");
        var prev = IconButton("\uE76B", "Previous page");
        var next = IconButton("\uE76C", "Next page");
        prev.IsEnabled = next.IsEnabled = false;
        var loading = new ProgressBar { IsIndeterminate = true, Visibility = Visibility.Collapsed };
        var missing = Stack(RustyUi.Empty(glyph, "Start with a battery report", "Generate or open one on the Health page."),
            ActionButton("Go to Health", () => { GoTo(0); return Task.CompletedTask; }));
        missing.VerticalAlignment = VerticalAlignment.Top;
        var noRows = RustyUi.Empty(glyph, "No matching readings", empty);
        noRows.Visibility = Visibility.Collapsed;
        int offset = 0, generation = 0;
        JsonElement[] rows = [];
        var chart = new Grid { Height = 68, ColumnSpacing = 2 };
        var chartNote = Note("");
        var plot = RustyUi.Inset(Stack(chart, chartNote));
        panes.Visibility = plot.Visibility = Visibility.Collapsed;
        var actions = RustyUi.Toolbar();
        var header = Stack(Card(Stack(options, Row(new Grid(), actions, RustyUi.Toolbar(count, prev, next)))), loading, info, plot);
        var content = Stack(header, panes, noRows);
        var surface = new ScrollViewer { Content = Stack(missing, content) };
        actions.Children.Add(ActionButton("Apply filters", () => Load(0), true));
        bool resetting = false;
        if (reset != null)
            actions.Children.Add(ActionButton("Reset", async () =>
            {
                resetting = true;
                try { reset(); }
                finally { resetting = false; }
                await Load(0);
            }));
        void Fit()
        {
            double room = Math.Clamp(surface.ActualHeight - header.ActualHeight - 12, 315, 940);
            list.MaxHeight = room - 64;
            selected.MaxHeight = panes.ActualWidth >= 810 ? room : double.PositiveInfinity;
        }
        surface.SizeChanged += (_, _) => Fit();
        header.SizeChanged += (_, _) => Fit();
        panes.SizeChanged += (_, _) => Fit();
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
                var columns = getColumns();
                selected.Content = null;
                labels.Child = ReportRow(columns);
                Populate(list, columns, rows);
                panes.Visibility = ShowIf(rows.Length > 0);
                noRows.Visibility = ShowIf(rows.Length == 0);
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
                            Height = 64 * value / peak, Opacity = opacity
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
                        string description = Describe(columns, rows[i]);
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
                info.Text = rows.Length == 0 ? "" : hint(data);
                info.Visibility = ShowIf(rows.Length > 0);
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
            Facts(("Full charge", Format(p.GetProperty("full"), " " + Units)),
                ("Design", Format(p.GetProperty("design"), " " + Units)),
                ("Cycles", Format(p.GetProperty("cycles"))), ("Health", Percent(health))));
        if (Number(health) is double level) panel.Children.Add(Meter("Capacity health", level));
        if (p.GetProperty("changed").GetBoolean()) panel.Children.Add(Body("Battery replacement reported."));
        foreach (string key in new[] { "active", "standby" })
        {
            var times = p.GetProperty(key);
            var share = row.GetProperty(key + "_share");
            panel.Children.Add(Heading(key == "active" ? "Active use" : "Connected standby"));
            panel.Children.Add(Facts(("AC", Duration(times.GetProperty("ac"))),
                ("Battery", Duration(times.GetProperty("dc"))), ("AC share", Percent(share))));
            if (Number(share) is double n) panel.Children.Add(Meter("Time on AC", n));
        }
        return panel;
    }

    private StackPanel PowerChange(JsonElement row) => Stack(
        Heading(row.GetProperty("power").ToString()),
        Body($"{row.GetProperty("begin")} – {row.GetProperty("end")}"),
        Facts(("State at start", row.GetProperty("state").ToString()),
            ("Elapsed", Duration(row.GetProperty("seconds"))),
            ("Net change", Signed(row.GetProperty("delta"), Units)),
            ("Average change", Format(row.GetProperty("rate"), $" {Units}/h", "+0.0;-0.0;0.0")),
            ("Before", $"{Format(row.GetProperty("before"), " " + Units)} · {Percent(row.GetProperty("from_pct"))}"),
            ("After", $"{Format(row.GetProperty("after"), " " + Units)} · {Percent(row.GetProperty("to_pct"))}")));

    private void Intervals(StackPanel panel, JsonElement row)
    {
        int count = row.GetProperty("count").GetInt32();
        int report = _reportVersion, start = 0;
        var ids = row.GetProperty("ids").EnumerateArray().Select(i => i.GetInt32()).ToArray();
        var title = Heading("");
        var parts = ReportList("Constituent intervals", 220);
        var endpoints = new Border();
        Column[] columns = [
            new("Started", 1.25, item => item.GetProperty("begin").ToString(), false),
            new("State", 1, item => item.GetProperty("state").ToString(), false),
            new("Change", 1.1, item => Signed(item.GetProperty("delta"), Units))
        ];
        JsonElement[] current = [];
        parts.SelectionChanged += (_, _) =>
        {
            if (parts.SelectedIndex < 0 || parts.SelectedIndex >= current.Length) return;
            endpoints.Child = RustyUi.Inset(PowerChange(current[parts.SelectedIndex]));
        };
        var previous = IconButton("\uE76B", "Previous intervals");
        var next = IconButton("\uE76C", "Next intervals");
        void Show(JsonElement page)
        {
            current = page.EnumerateArray().ToArray();
            Populate(parts, columns, current);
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
        panel.Children.Add(count > 32 ? RustyUi.Toolbar(title, previous, next) : title);
        panel.Children.Add(ReportRow(columns));
        panel.Children.Add(parts);
        panel.Children.Add(endpoints);
    }

    private StackPanel SessionDetail(JsonElement row)
    {
        var panel = PowerChange(row);
        if (row.GetProperty("count").GetInt32() > 1) Intervals(panel, row);
        return panel;
    }

    private StackPanel NightDetail(JsonElement row)
    {
        var panel = Stack(Heading($"Night of {row.GetProperty("date")}"),
            Facts(("Observed", Duration(row.GetProperty("seconds"))),
                ("Net loss", Format(row.GetProperty("loss"), " " + Units)),
                ("Per hour", Format(row.GetProperty("rate"), $" {Units}/h", "N1")),
                ("Percentage points lost", Format(row.GetProperty("points"), "", "N1")),
                ("Overlaps skipped", row.GetProperty("overlaps").ToString())),
            Note("This includes active use; Windows does not establish what caused the drain."));
        Intervals(panel, row);
        return panel;
    }
}