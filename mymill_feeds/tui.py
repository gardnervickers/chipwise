from __future__ import annotations

from dataclasses import replace

from textual.app import App, ComposeResult
from textual.containers import Horizontal, Vertical, VerticalScroll
from textual.screen import ModalScreen
from textual.suggester import SuggestFromList
from textual.widgets import (
    Button,
    Checkbox,
    DataTable,
    Footer,
    Header,
    Input,
    Label,
    OptionList,
    Select,
    Static,
    TabbedContent,
    TabPane,
)

from .calculator import CalculationOutcome, calculate
from .models import GeometrySource, MachineProfile, MaterialProfile, Range, ToolFamilyProfile, ToolMaterialAdjustment, ToolMaterialOverride, ToolProfile, ToolingRecommendation
from .profiles import load_strategy_profile
from .repository import ReferentialIntegrityError, YamlRepository
from .session import SessionState, default_session_path, load_session, save_session


def _preserved(getter, record_id: str, names: tuple[str, ...]) -> dict:
    try:
        existing = getter(record_id)
    except (FileNotFoundError, KeyError, ValueError):
        return {}
    return {name: getattr(existing, name) for name in names}


def _float(text: str, label: str) -> float:
    try:
        return float(text)
    except ValueError as exc:
        raise ValueError(f"{label} must be a number") from exc


def _optional_float(text: str) -> float | None:
    if not text.strip():
        return None
    return float(text)


def _int(text: str, label: str) -> int:
    try:
        return int(text)
    except ValueError as exc:
        raise ValueError(f"{label} must be an integer") from exc


def _range_text(value_range: Range) -> str:
    if abs(value_range.minimum - value_range.maximum) < 1e-9:
        return f"{value_range.minimum:.4f}"
    return f"{value_range.minimum:.4f} - {value_range.maximum:.4f}"


def _select_options(values: list[str]) -> list[tuple[str, str]]:
    return [(value, value) for value in values]


def _tool_name(tool: ToolProfile) -> str:
    return tool.name or tool.product_name or tool.tool_id or "Unnamed Tool"


def _tool_number_text(tool: ToolProfile) -> str:
    return "-" if tool.tool_number is None else f"T{tool.tool_number}"


def _tool_diameter_text(tool: ToolProfile) -> str:
    return f"{tool.diameter_mm:.3f}"


def _tool_flutes_text(tool: ToolProfile) -> str:
    return f"{tool.flutes}F"


def _tool_row(tool_id: str, tool: ToolProfile) -> tuple[str, str, str, str, str, str]:
    return (
        _tool_number_text(tool),
        _tool_name(tool),
        _tool_diameter_text(tool),
        _tool_flutes_text(tool),
        tool.family,
        tool.status,
    )


def _tool_picker_label(tool_id: str, tool: ToolProfile | None) -> str:
    if tool is None:
        return tool_id or "-"
    return f"{_tool_number_text(tool)} {_tool_name(tool)} | {_tool_diameter_text(tool)} mm | {_tool_flutes_text(tool)}"


def _strategy_label(strategy_id: str) -> str:
    return strategy_id.replace("_", " ").title()


DEFLECTION_PRESETS: dict[str, float] = {
    "finish": 0.008,
    "standard": 0.012,
    "roughing": 0.018,
}


def _material_row(material: MaterialProfile) -> tuple[str, str, str]:
    return (
        material.name,
        f"{material.unit_power_kw_per_cm3_min:.4f}",
        material.description or "-",
    )


def _tool_family_row(family: ToolFamilyProfile) -> tuple[str, str, str, str]:
    return (
        family.name,
        family.geometry,
        "yes" if family.ballnose else "no",
        family.description or "-",
    )


class ChoiceScreen(ModalScreen[str | None]):
    CSS = """
    ChoiceScreen {
      align: center middle;
    }
    #choice-dialog {
      width: 72;
      height: 28;
      padding: 1 2;
      background: $surface;
      border: round $accent;
    }
    #choice-options {
      height: 1fr;
      margin: 1 0;
    }
    """

    def __init__(self, title: str, options: list[str], current: str | None = None) -> None:
        super().__init__()
        self.title = title
        self.options = options
        self.current = current
        self.filtered: list[str] = []

    def compose(self) -> ComposeResult:
        with Vertical(id="choice-dialog"):
            yield Label(self.title)
            yield Input(placeholder=f"Filter... current: {self.current}" if self.current else "Filter...", id="choice-filter")
            yield OptionList(id="choice-options")
            with Horizontal():
                yield Button("Select", id="choice-select", variant="primary")
                yield Button("Cancel", id="choice-cancel")

    def on_mount(self) -> None:
        self._refresh_options()

    def on_input_changed(self, event: Input.Changed) -> None:
        if event.input.id == "choice-filter":
            self._refresh_options(event.value)

    def on_input_submitted(self, event: Input.Submitted) -> None:
        if event.input.id == "choice-filter":
            self._select_current()

    def on_button_pressed(self, event: Button.Pressed) -> None:
        if event.button.id == "choice-select":
            self._select_current()
        if event.button.id == "choice-cancel":
            self.dismiss(None)

    def on_option_list_option_selected(self, event: OptionList.OptionSelected) -> None:
        if event.option_list.id == "choice-options":
            self._select_current()

    def _refresh_options(self, filter_text: str = "") -> None:
        query = filter_text.strip().lower()
        if query:
            self.filtered = [option for option in self.options if query in option.lower()]
        else:
            self.filtered = list(self.options)
        option_list = self.query_one("#choice-options", OptionList)
        option_list.clear_options()
        option_list.add_options(self.filtered)
        if self.filtered:
            option_list.highlighted = 0

    def _select_current(self) -> None:
        option_list = self.query_one("#choice-options", OptionList)
        if option_list.highlighted is None or option_list.highlighted < 0 or option_list.highlighted >= len(self.filtered):
            self.dismiss(None)
            return
        self.dismiss(self.filtered[option_list.highlighted])


class ToolChoiceScreen(ModalScreen[str | None]):
    CSS = """
    ToolChoiceScreen {
      align: center middle;
    }
    #tool-choice-dialog {
      width: 116;
      height: 30;
      padding: 1 2;
      background: $surface;
      border: round $accent;
    }
    #tool-choice-table {
      height: 1fr;
      margin: 1 0;
    }
    """

    def __init__(self, repo: YamlRepository, current: str | None = None) -> None:
        super().__init__()
        self.repo = repo
        self.current = current
        self.filtered_ids: list[str] = []

    def compose(self) -> ComposeResult:
        with Vertical(id="tool-choice-dialog"):
            yield Label("Choose Tool")
            yield Input(placeholder=f"Filter... current: {self.current}" if self.current else "Filter...", id="tool-choice-filter")
            yield DataTable(id="tool-choice-table")
            with Horizontal():
                yield Button("Select", id="tool-choice-select", variant="primary")
                yield Button("Cancel", id="tool-choice-cancel")

    def on_mount(self) -> None:
        table = self.query_one("#tool-choice-table", DataTable)
        table.cursor_type = "row"
        table.zebra_stripes = True
        table.add_columns("Tool", "Name", "Dia (mm)", "Flutes", "Family", "Status")
        self._refresh_rows()

    def on_input_changed(self, event: Input.Changed) -> None:
        if event.input.id == "tool-choice-filter":
            self._refresh_rows(event.value)

    def on_input_submitted(self, event: Input.Submitted) -> None:
        if event.input.id == "tool-choice-filter":
            self._select_current()

    def on_button_pressed(self, event: Button.Pressed) -> None:
        if event.button.id == "tool-choice-select":
            self._select_current()
        if event.button.id == "tool-choice-cancel":
            self.dismiss(None)

    def on_data_table_row_selected(self, event: DataTable.RowSelected) -> None:
        if event.data_table.id == "tool-choice-table":
            self._select_current()

    def _refresh_rows(self, filter_text: str = "") -> None:
        query = filter_text.strip().lower()
        table = self.query_one("#tool-choice-table", DataTable)
        table.clear()
        self.filtered_ids = []
        tool_ids = self.repo.list_tools()
        for tool_id in tool_ids:
            tool = self.repo.get_tool(tool_id)
            haystack = " ".join(
                [
                    tool_id,
                    _tool_number_text(tool),
                    _tool_name(tool),
                    tool.family,
                    tool.status,
                    tool.manufacturer,
                    tool.product_name,
                    tool.tool_material,
                    f"{tool.diameter_mm:.3f}",
                    str(tool.flutes),
                ]
            ).lower()
            if query and query not in haystack:
                continue
            self.filtered_ids.append(tool_id)
            table.add_row(*_tool_row(tool_id, tool), key=tool_id)
        if not self.filtered_ids:
            return
        current_index = 0
        if self.current and self.current in self.filtered_ids:
            current_index = self.filtered_ids.index(self.current)
        table.move_cursor(row=current_index, column=0)

    def _select_current(self) -> None:
        table = self.query_one("#tool-choice-table", DataTable)
        row = table.cursor_row
        if row < 0 or row >= len(self.filtered_ids):
            self.dismiss(None)
            return
        self.dismiss(self.filtered_ids[row])


class PromptScreen(ModalScreen[str | None]):
    CSS = """
    PromptScreen {
      align: center middle;
    }
    #prompt-dialog {
      width: 72;
      padding: 1 2;
      background: $surface;
      border: round $accent;
    }
    """

    def __init__(self, title: str, placeholder: str = "", value: str = "") -> None:
        super().__init__()
        self.title = title
        self.placeholder = placeholder
        self.value = value

    def compose(self) -> ComposeResult:
        with Vertical(id="prompt-dialog"):
            yield Label(self.title)
            yield Input(value=self.value, placeholder=self.placeholder, id="prompt-input")
            with Horizontal():
                yield Button("OK", id="prompt-ok", variant="primary")
                yield Button("Cancel", id="prompt-cancel")

    def on_mount(self) -> None:
        self.query_one("#prompt-input", Input).focus()

    def on_input_submitted(self, event: Input.Submitted) -> None:
        if event.input.id == "prompt-input":
            self.dismiss(event.value.strip() or None)

    def on_button_pressed(self, event: Button.Pressed) -> None:
        if event.button.id == "prompt-ok":
            self.dismiss(self.query_one("#prompt-input", Input).value.strip() or None)
        if event.button.id == "prompt-cancel":
            self.dismiss(None)


class ConfirmScreen(ModalScreen[bool]):
    CSS = """
    ConfirmScreen {
      align: center middle;
    }
    #confirm-dialog {
      width: 72;
      padding: 1 2;
      background: $surface;
      border: round $warning;
    }
    """

    def __init__(self, message: str) -> None:
        super().__init__()
        self.message = message

    def compose(self) -> ComposeResult:
        with Vertical(id="confirm-dialog"):
            yield Label(self.message)
            with Horizontal():
                yield Button("Delete", id="confirm-yes", variant="error")
                yield Button("Cancel", id="confirm-no")

    def on_button_pressed(self, event: Button.Pressed) -> None:
        self.dismiss(event.button.id == "confirm-yes")


class CalculatorPane(Static):
    def __init__(self, repo: YamlRepository, session: SessionState) -> None:
        super().__init__()
        self.repo = repo
        self.session = session
        self.last_outcome: CalculationOutcome | None = None

    def compose(self) -> ComposeResult:
        with Horizontal(id="calculator-layout"):
            with Vertical(id="calculator-selectors"):
                yield Label("Selections", classes="pane-title")
                yield Button("", id="calc-machine")
                yield Button("", id="calc-tool")
                yield Button("", id="calc-material")
                yield Button("", id="calc-strategy")
            with VerticalScroll(id="calculator-inputs"):
                yield Label("Operation", classes="pane-title")
                yield Label("DOC Range")
                yield Input(value=self.session.doc_min, placeholder="DOC min mm", id="calc-doc-min")
                yield Input(value=self.session.doc_max, placeholder="DOC max mm", id="calc-doc-max")
                yield Label("WOC Range")
                yield Input(value=self.session.woc_min, placeholder="WOC min mm", id="calc-woc-min")
                yield Input(value=self.session.woc_max, placeholder="WOC max mm", id="calc-woc-max")
                yield Label("Overrides", classes="pane-title")
                yield Checkbox("Use default surface speed", value=self.session.use_surface_speed_defaults, id="calc-use-surface-defaults")
                yield Input(value=self.session.surface_speed_min, placeholder="Surface speed min m/min", id="calc-surface-min")
                yield Input(value=self.session.surface_speed_max, placeholder="Surface speed max m/min", id="calc-surface-max")
                yield Checkbox("Use default chipload", value=self.session.use_chipload_defaults, id="calc-use-chipload-defaults")
                yield Input(value=self.session.chipload_min, placeholder="Chipload min mm", id="calc-chipload-min")
                yield Input(value=self.session.chipload_max, placeholder="Chipload max mm", id="calc-chipload-max")
                yield Label("Optimizer Constraints", classes="pane-title")
                yield Select(
                    options=[
                        ("Tool Default", "tool_default"),
                        ("Finish", "finish"),
                        ("Standard", "standard"),
                        ("Roughing", "roughing"),
                        ("Custom", "custom"),
                    ],
                    value=self.session.max_deflection_mode,
                    allow_blank=False,
                    id="calc-max-deflection-mode",
                )
                yield Input(value=self.session.max_deflection_custom, placeholder="Custom max deflection mm", id="calc-max-deflection")
                yield Input(value=self.session.rpm_cap, placeholder="RPM cap", id="calc-rpm-cap")
                with Horizontal(classes="button-row"):
                    yield Button("Restore Defaults", id="calc-reset")
                yield Static("", id="calc-validation")
            with VerticalScroll(id="calculator-results"):
                yield Label("Resolved Defaults", classes="pane-title")
                yield Static("", id="calc-defaults")
                yield Label("Recommendation", classes="pane-title")
                yield Static("No calculation yet.", id="calc-result")
                yield Static("", id="calc-error")

    def on_mount(self) -> None:
        self.ensure_valid_session()
        self._sync_selection_buttons()
        self._refresh_override_inputs()
        self.calculate_current(silent=True)

    def ensure_valid_session(self) -> None:
        self.session.machine_id = self.repo.next_valid_selection("machines", self.session.machine_id) or "mymill"
        self.session.tool_id = self.repo.next_valid_selection("tools", self.session.tool_id) or ""
        self.session.material_id = self.repo.next_valid_selection("materials", self.session.material_id) or "aluminum"
        self.session.strategy_id = self.repo.next_valid_selection("strategies", self.session.strategy_id) or "standard"
        if self.session.max_deflection_mode not in {"tool_default", "finish", "standard", "roughing", "custom"}:
            self.session.max_deflection_mode = "tool_default"

    def refresh_catalogs(self) -> None:
        self.ensure_valid_session()
        self._sync_selection_buttons()
        self.calculate_current(silent=True)

    def on_button_pressed(self, event: Button.Pressed) -> None:
        button_id = event.button.id
        if button_id == "calc-reset":
            self._restore_defaults()
        elif button_id == "calc-machine":
            self.run_worker(self._pick_machine())
        elif button_id == "calc-tool":
            self.run_worker(self._pick_tool())
        elif button_id == "calc-material":
            self.run_worker(self._pick_material())
        elif button_id == "calc-strategy":
            self.run_worker(self._pick_strategy())

    def on_input_changed(self, event: Input.Changed) -> None:
        if event.input.id and event.input.id.startswith("calc-"):
            self.calculate_current(silent=True)

    def on_select_changed(self, event: Select.Changed) -> None:
        if event.select.id == "calc-max-deflection-mode":
            self._refresh_override_inputs()
            self.calculate_current(silent=True)

    def on_checkbox_changed(self, event: Checkbox.Changed) -> None:
        if event.checkbox.id in {"calc-use-surface-defaults", "calc-use-chipload-defaults"}:
            self._refresh_override_inputs()
            self.calculate_current(silent=True)

    def _sync_selection_buttons(self) -> None:
        self.query_one("#calc-machine", Button).label = f"Machine: {self.session.machine_id}"
        tool_label = self.session.tool_id or "-"
        if self.session.tool_id:
            try:
                tool_label = _tool_picker_label(self.session.tool_id, self.repo.get_tool(self.session.tool_id))
            except FileNotFoundError:
                tool_label = self.session.tool_id
        self.query_one("#calc-tool", Button).label = f"Tool: {tool_label}"
        self.query_one("#calc-material", Button).label = f"Material: {self.session.material_id}"
        self.query_one("#calc-strategy", Button).label = f"Mode: {_strategy_label(self.session.strategy_id)}"

    def _restore_defaults(self) -> None:
        self.query_one("#calc-use-surface-defaults", Checkbox).value = True
        self.query_one("#calc-use-chipload-defaults", Checkbox).value = True
        self.query_one("#calc-surface-min", Input).value = ""
        self.query_one("#calc-surface-max", Input).value = ""
        self.query_one("#calc-chipload-min", Input).value = ""
        self.query_one("#calc-chipload-max", Input).value = ""
        self.query_one("#calc-max-deflection-mode", Select).value = "tool_default"
        self.query_one("#calc-max-deflection", Input).value = ""
        self.query_one("#calc-rpm-cap", Input).value = ""
        self._refresh_override_inputs()
        self.calculate_current(silent=True)

    async def _pick_machine(self) -> None:
        await self._pick_value("machines", "Choose Machine", self.repo.list_machines(), "machine_id")

    async def _pick_tool(self) -> None:
        chosen = await self.app.push_screen_wait(ToolChoiceScreen(self.repo, self.session.tool_id))
        if chosen:
            self.session.tool_id = chosen
            self._sync_selection_buttons()
            self.calculate_current(silent=True)

    async def _pick_material(self) -> None:
        await self._pick_value("materials", "Choose Material", self.repo.list_materials(), "material_id")

    async def _pick_strategy(self) -> None:
        strategy_map = {_strategy_label(strategy_id): strategy_id for strategy_id in self.repo.list_strategies()}
        current = _strategy_label(self.session.strategy_id)
        chosen = await self.app.push_screen_wait(ChoiceScreen("Choose Cutting Mode", list(strategy_map.keys()), current))
        if chosen:
            self.session.strategy_id = strategy_map[chosen]
            self._sync_selection_buttons()
            self.calculate_current(silent=True)

    async def _pick_value(self, kind: str, title: str, options: list[str], field_name: str) -> None:
        current = getattr(self.session, field_name)
        chosen = await self.app.push_screen_wait(ChoiceScreen(title, options, current))
        if chosen:
            setattr(self.session, field_name, chosen)
            self._sync_selection_buttons()
            self.calculate_current(silent=True)

    def _refresh_override_inputs(self) -> None:
        use_surface_defaults = self.query_one("#calc-use-surface-defaults", Checkbox).value
        use_chipload_defaults = self.query_one("#calc-use-chipload-defaults", Checkbox).value
        deflection_mode = str(self.query_one("#calc-max-deflection-mode", Select).value)
        self.query_one("#calc-surface-min", Input).disabled = use_surface_defaults
        self.query_one("#calc-surface-max", Input).disabled = use_surface_defaults
        self.query_one("#calc-chipload-min", Input).disabled = use_chipload_defaults
        self.query_one("#calc-chipload-max", Input).disabled = use_chipload_defaults
        self.query_one("#calc-max-deflection", Input).disabled = deflection_mode != "custom"

    def calculate_current(self, silent: bool = False) -> None:
        validation = self.query_one("#calc-validation", Static)
        error_box = self.query_one("#calc-error", Static)
        try:
            machine = self.repo.get_machine(self.session.machine_id)
            tool = self.repo.get_tool(self.session.tool_id)
            material = self.repo.get_material(self.session.material_id)
            strategy = load_strategy_profile(self.session.strategy_id)
            doc_range = self._range_from_inputs("doc")
            woc_range = self._range_from_inputs("woc")
            surface_range = self._optional_override_range("surface")
            chipload_range = self._optional_override_range("chipload")
            max_deflection = self._selected_max_deflection()
            rpm_cap = _optional_float(self.query_one("#calc-rpm-cap", Input).value)
        except (FileNotFoundError, ValueError) as exc:
            validation.update(str(exc))
            error_box.update("")
            return
        if max_deflection is not None and max_deflection <= 0:
            validation.update("Max deflection override must be greater than zero")
            error_box.update("")
            return
        if rpm_cap is not None and rpm_cap <= 0:
            validation.update("RPM cap must be greater than zero")
            error_box.update("")
            return

        outcome = calculate(
            machine,
            tool,
            material,
            strategy,
            doc_mm=doc_range,
            woc_mm=woc_range,
            surface_speed=surface_range,
            chipload=chipload_range,
            max_deflection_mm=max_deflection,
            rpm_cap=rpm_cap,
        )
        self.last_outcome = outcome
        validation.update("")
        self.query_one("#calc-defaults", Static).update(self._render_defaults(outcome))
        if outcome.result is not None:
            self.query_one("#calc-result", Static).update(self._render_result(outcome.result))
            error_box.update("")
        else:
            if outcome.best_attempt is not None:
                error_box.update(f"{outcome.error}\n\nBest attempt:\n{self._render_result(outcome.best_attempt)}")
            else:
                error_box.update(outcome.error or "Calculation failed")
        self._capture_session()
        if not silent:
            self.app.notify("Feeds and speeds updated", title="mymill-feeds")

    def _capture_session(self) -> None:
        self.session.doc_min = self.query_one("#calc-doc-min", Input).value
        self.session.doc_max = self.query_one("#calc-doc-max", Input).value
        self.session.woc_min = self.query_one("#calc-woc-min", Input).value
        self.session.woc_max = self.query_one("#calc-woc-max", Input).value
        self.session.use_surface_speed_defaults = self.query_one("#calc-use-surface-defaults", Checkbox).value
        self.session.surface_speed_min = self.query_one("#calc-surface-min", Input).value
        self.session.surface_speed_max = self.query_one("#calc-surface-max", Input).value
        self.session.use_chipload_defaults = self.query_one("#calc-use-chipload-defaults", Checkbox).value
        self.session.chipload_min = self.query_one("#calc-chipload-min", Input).value
        self.session.chipload_max = self.query_one("#calc-chipload-max", Input).value
        self.session.max_deflection_mode = str(self.query_one("#calc-max-deflection-mode", Select).value)
        self.session.max_deflection_custom = self.query_one("#calc-max-deflection", Input).value
        self.session.rpm_cap = self.query_one("#calc-rpm-cap", Input).value
        self.app.save_session_state(self.session)

    def _range_from_inputs(self, prefix: str) -> Range:
        minimum = _float(self.query_one(f"#calc-{prefix}-min", Input).value, f"{prefix.upper()} minimum")
        maximum = _float(self.query_one(f"#calc-{prefix}-max", Input).value, f"{prefix.upper()} maximum")
        return Range(minimum, maximum)

    def _optional_override_range(self, prefix: str) -> Range | None:
        use_defaults = self.query_one(f"#calc-use-{prefix}-defaults", Checkbox).value
        if use_defaults:
            return None
        minimum = _float(self.query_one(f"#calc-{prefix}-min", Input).value, f"{prefix} minimum")
        maximum = _float(self.query_one(f"#calc-{prefix}-max", Input).value, f"{prefix} maximum")
        return Range(minimum, maximum)

    def _selected_max_deflection(self) -> float | None:
        mode = str(self.query_one("#calc-max-deflection-mode", Select).value)
        if mode == "tool_default":
            return None
        if mode == "custom":
            value = _optional_float(self.query_one("#calc-max-deflection", Input).value)
            return value
        return DEFLECTION_PRESETS[mode]

    def _render_defaults(self, outcome: CalculationOutcome) -> str:
        lines = []
        for key in ("surface_speed", "chipload"):
            resolved = outcome.defaults[key]
            lines.append(f"{resolved.label}: { _range_text(resolved.final_range)}")
            lines.append(f"  Base: {_range_text(resolved.base_range)}")
            lines.append(f"  Source: {resolved.summary}")
        return "\n".join(lines)

    def _render_result(self, result) -> str:
        lines = [
            f"RPM: {result.rpm:.0f}",
            f"Feed: {result.feed_mm_min:.1f} mm/min",
            f"Plunge: {result.plunge_mm_min:.1f} mm/min",
            f"DOC: {result.doc_mm:.3f} mm",
            f"WOC: {result.woc_mm:.3f} mm",
            f"Surface Speed: {result.surface_speed_m_min:.1f} m/min",
            f"Chipload: {result.chipload_mm:.4f} mm/tooth",
            "",
            f"MRR: {result.mrr_cm3_min:.2f} cm^3/min",
            f"Power: {result.power_kw:.3f} kW",
            f"Torque: {result.torque_nm:.3f} Nm",
            f"Deflection: {result.deflection_mm:.4f} mm",
            "",
            "Limiting Constraints:",
        ]
        for name in result.limiting_constraints:
            ratio = result.constraint_utilization.get(name, 0.0) * 100.0
            lines.append(f"  {name}: {ratio:.1f}%")
        if result.violations:
            lines.extend(["", "Violations:"])
            for name, value in sorted(result.violations.items()):
                lines.append(f"  {name}: {value:.4f}")
        return "\n".join(lines)


class BaseEditor(Static):
    KIND = ""
    MANAGE_TITLE = ""
    AUTO_SAVE = False
    DRAFT_CREATE = False

    def __init__(self, repo: YamlRepository) -> None:
        super().__init__()
        self.repo = repo
        self.current_id: str | None = None
        self.creating = False
        self._dirty = False

    def compose(self) -> ComposeResult:
        with Vertical():
            yield Label(self.MANAGE_TITLE, classes="pane-title")
            yield Select(options=[], prompt="Select record", allow_blank=True, id=f"{self.KIND}-select")
            with Horizontal(classes="button-row"):
                yield Button("New", id=f"{self.KIND}-new")
                yield Button("Duplicate", id=f"{self.KIND}-duplicate")
                yield Button("Delete", id=f"{self.KIND}-delete", variant="error")
                yield Button("Save", id=f"{self.KIND}-save", variant="primary")
                yield Button("Reset", id=f"{self.KIND}-reset")
            yield Static("", id=f"{self.KIND}-status")
            yield VerticalScroll(id=f"{self.KIND}-form")

    def on_mount(self) -> None:
        pass

    def refresh_choices(self, keep_current: bool = True) -> None:
        values = self.record_ids()
        select = self.query_one(f"#{self.KIND}-select", Select)
        select.set_options(_select_options(values))
        if not values:
            self.current_id = None
            return
        candidate = self.current_id if keep_current and self.current_id in values else values[0]
        self.current_id = candidate
        select.value = candidate
        self.load_record(candidate)

    def on_select_changed(self, event: Select.Changed) -> None:
        if event.select.id == f"{self.KIND}-select" and event.value != Select.BLANK:
            self.current_id = str(event.value)
            self.creating = False
            self.load_record(self.current_id)

    def on_button_pressed(self, event: Button.Pressed) -> None:
        button_id = event.button.id
        if button_id == f"{self.KIND}-new":
            self.run_worker(self.create_record())
        elif button_id == f"{self.KIND}-duplicate":
            self.run_worker(self.duplicate_record())
        elif button_id == f"{self.KIND}-delete":
            self.run_worker(self.delete_record())
        elif button_id == f"{self.KIND}-save":
            self.save_current()
        elif button_id == f"{self.KIND}-reset":
            if self.current_id:
                self.load_record(self.current_id)

    def on_input_blurred(self, event: Input.Blurred) -> None:
        if not self.AUTO_SAVE:
            return
        if event.input.id and event.input.id.startswith(f"{self.KIND}-") and not event.input.id.endswith("-filter"):
            self.maybe_commit_current()

    def on_input_submitted(self, event: Input.Submitted) -> None:
        if not self.AUTO_SAVE:
            return
        if event.input.id and event.input.id.startswith(f"{self.KIND}-") and not event.input.id.endswith("-filter"):
            self.maybe_commit_current()

    def on_checkbox_changed(self, event: Checkbox.Changed) -> None:
        if not self.AUTO_SAVE:
            return
        if event.checkbox.id and event.checkbox.id.startswith(f"{self.KIND}-"):
            self._mark_dirty()

    async def create_record(self) -> None:
        if self.DRAFT_CREATE:
            if not self.maybe_commit_current():
                return
            self.current_id = self._draft_row_key()
            self.creating = True
            self._dirty = False
            await self.load_blank(self.current_id, "")
            self.refresh_choices()
            return
        raw_name = await self.app.push_screen_wait(PromptScreen(f"New {self.MANAGE_TITLE[:-1]} name"))
        if not raw_name:
            return
        record_id = self.repo.slugify(raw_name)
        self.current_id = record_id
        self.creating = True
        await self.load_blank(record_id, raw_name)

    async def duplicate_record(self) -> None:
        if not self.current_id:
            return
        new_id = await self.app.push_screen_wait(PromptScreen("Duplicate to new id", value=f"{self.current_id}_copy"))
        if not new_id:
            return
        new_id = self.repo.slugify(new_id)
        try:
            self.perform_duplicate(self.current_id, new_id)
        except Exception as exc:  # noqa: BLE001
            self.set_status(str(exc), error=True)
            return
        self.current_id = new_id
        self.creating = False
        self._dirty = False
        self.refresh_choices()
        self.app.refresh_catalog_views(exclude=self.selection_kind())

    async def delete_record(self) -> None:
        if not self.current_id:
            return
        if self.DRAFT_CREATE and self.creating and self.current_id == self._draft_row_key():
            self.creating = False
            self._dirty = False
            self.current_id = self.repo.next_valid_selection(self.selection_kind())
            self.refresh_choices()
            self.set_status("Discarded draft")
            return
        confirmed = await self.app.push_screen_wait(ConfirmScreen(f"Delete {self.current_id}?"))
        if not confirmed:
            return
        try:
            self.perform_delete(self.current_id)
        except ReferentialIntegrityError as exc:
            self.set_status(str(exc), error=True)
            return
        except Exception as exc:  # noqa: BLE001
            self.set_status(str(exc), error=True)
            return
        self.current_id = self.repo.next_valid_selection(self.selection_kind())
        self._dirty = False
        self.refresh_choices()
        self.app.refresh_catalog_views(exclude=self.selection_kind())

    def save_current(self, *, notify_error: bool = True) -> bool:
        try:
            record_id, saved = self.build_record()
            if not record_id:
                raise ValueError("Record ID is required")
            self.perform_save(record_id, saved)
        except Exception as exc:  # noqa: BLE001
            self.set_status(str(exc), error=notify_error)
            return False
        self.current_id = record_id
        self.creating = False
        self._dirty = False
        self.refresh_choices()
        self.app.refresh_catalog_views(exclude=self.selection_kind())
        self.set_status(f"Saved {record_id}")
        return True

    def set_status(self, message: str, error: bool = False) -> None:
        status = self.query_one(f"#{self.KIND}-status", Static)
        status.update(message)
        if error:
            self.app.notify(message, severity="error", title=self.MANAGE_TITLE)

    def maybe_commit_current(self) -> bool:
        if self.creating and self.is_blank_form():
            self.creating = False
            self._dirty = False
            self.current_id = self.repo.next_valid_selection(self.selection_kind())
            self.refresh_choices()
            self.set_status("Discarded blank draft")
            return True
        if not self.AUTO_SAVE:
            return True
        if self.creating or self._dirty:
            return self.save_current(notify_error=False)
        return True

    def _draft_row_key(self) -> str:
        return f"__new_{self.KIND}__"

    def _mark_dirty(self) -> None:
        self._dirty = True

    def _mark_clean(self) -> None:
        self._dirty = False

    def is_blank_form(self) -> bool:
        return False

    def selection_kind(self) -> str:
        raise NotImplementedError

    def record_ids(self) -> list[str]:
        raise NotImplementedError

    def load_record(self, record_id: str) -> None:
        raise NotImplementedError

    async def load_blank(self, record_id: str, raw_name: str) -> None:
        raise NotImplementedError

    def build_record(self):
        raise NotImplementedError

    def perform_save(self, record_id: str, record) -> None:
        raise NotImplementedError

    def perform_delete(self, record_id: str) -> None:
        raise NotImplementedError

    def perform_duplicate(self, source_id: str, new_id: str) -> None:
        raise NotImplementedError


class MachineEditor(BaseEditor):
    KIND = "machines"
    MANAGE_TITLE = "Machines"

    def compose(self) -> ComposeResult:
        yield from super().compose()

    async def on_mount(self) -> None:
        await self._build_form()
        self.refresh_choices()

    async def load_blank(self, record_id: str, raw_name: str) -> None:
        self._set_form(record_id, MachineProfile(record_id, 300, 4250, 3500, 6000, 0.746))

    def selection_kind(self) -> str:
        return "machines"

    def record_ids(self) -> list[str]:
        return self.repo.list_machines()

    def load_record(self, record_id: str) -> None:
        self._set_form(record_id, self.repo.get_machine(record_id))

    def perform_save(self, record_id: str, record: MachineProfile) -> None:
        self.repo.save_machine(record_id, record)

    def perform_delete(self, record_id: str) -> None:
        self.repo.delete_machine(record_id)

    def perform_duplicate(self, source_id: str, new_id: str) -> None:
        self.repo.duplicate_machine(source_id, new_id)

    def build_record(self) -> tuple[str, MachineProfile]:
        record_id = self.query_one("#machines-record-id", Input).value.strip()
        return record_id, MachineProfile(
            name=record_id,
            min_rpm=_float(self.query_one("#machines-min-rpm", Input).value, "Minimum RPM"),
            max_rpm=_float(self.query_one("#machines-max-rpm", Input).value, "Maximum RPM"),
            peak_torque_rpm=_float(self.query_one("#machines-peak-rpm", Input).value, "Peak torque RPM"),
            max_feed_mm_min=_float(self.query_one("#machines-max-feed", Input).value, "Max feed"),
            spindle_power_kw=_float(self.query_one("#machines-power", Input).value, "Spindle power"),
            description=self.query_one("#machines-description", Input).value,
            power_scale=_float(self.query_one("#machines-power-scale", Input).value, "Power scale"),
            torque_scale=_float(self.query_one("#machines-torque-scale", Input).value, "Torque scale"),
            surface_speed_scale=_float(self.query_one("#machines-surface-scale", Input).value, "Surface speed scale"),
            chipload_scale=_float(self.query_one("#machines-chipload-scale", Input).value, "Chipload scale"),
            # Fields without form controls are carried over from the saved record.
            **_preserved(self.repo.get_machine, record_id, ("max_thrust_n", "speed_ranges", "max_accel_mm_s2",
                                                            "energy_factors", "holder_compliance_um_per_n")),
        )

    async def _build_form(self) -> None:
        container = self.query_one("#machines-form", VerticalScroll)
        await container.mount(
            Label("Record ID"),
            Input(id="machines-record-id", disabled=True),
            Label("Description"),
            Input(id="machines-description"),
            Label("Minimum RPM"),
            Input(id="machines-min-rpm"),
            Label("Maximum RPM"),
            Input(id="machines-max-rpm"),
            Label("Peak Torque RPM"),
            Input(id="machines-peak-rpm"),
            Label("Maximum Feed (mm/min)"),
            Input(id="machines-max-feed"),
            Label("Spindle Power (kW)"),
            Input(id="machines-power"),
            Label("Power Scale"),
            Input(id="machines-power-scale"),
            Label("Torque Scale"),
            Input(id="machines-torque-scale"),
            Label("Surface Speed Scale"),
            Input(id="machines-surface-scale"),
            Label("Chipload Scale"),
            Input(id="machines-chipload-scale"),
        )

    def _set_form(self, record_id: str, machine: MachineProfile) -> None:
        self.query_one("#machines-record-id", Input).value = record_id
        self.query_one("#machines-description", Input).value = machine.description
        self.query_one("#machines-min-rpm", Input).value = str(machine.min_rpm)
        self.query_one("#machines-max-rpm", Input).value = str(machine.max_rpm)
        self.query_one("#machines-peak-rpm", Input).value = str(machine.peak_torque_rpm)
        self.query_one("#machines-max-feed", Input).value = str(machine.max_feed_mm_min)
        self.query_one("#machines-power", Input).value = str(machine.spindle_power_kw)
        self.query_one("#machines-power-scale", Input).value = str(machine.power_scale)
        self.query_one("#machines-torque-scale", Input).value = str(machine.torque_scale)
        self.query_one("#machines-surface-scale", Input).value = str(machine.surface_speed_scale)
        self.query_one("#machines-chipload-scale", Input).value = str(machine.chipload_scale)


class MaterialEditor(BaseEditor):
    KIND = "materials"
    MANAGE_TITLE = "Materials"
    DRAFT_CREATE = True

    def __init__(self, repo: YamlRepository) -> None:
        super().__init__(repo)
        self.tool_material_keys: list[str] = []
        self.filtered_material_ids: list[str] = []

    def compose(self) -> ComposeResult:
        with Vertical():
            yield Label(self.MANAGE_TITLE, classes="pane-title")
            yield Input(placeholder="Filter materials...", id="materials-filter")
            yield DataTable(id="materials-table")
            with Horizontal(classes="button-row"):
                yield Button("New", id="materials-new")
                yield Button("Duplicate", id="materials-duplicate")
                yield Button("Delete", id="materials-delete", variant="error")
                yield Button("Save", id="materials-save", variant="primary")
                yield Button("Reset", id="materials-reset")
            yield Static("", id="materials-status")
            yield VerticalScroll(id="materials-form")

    async def on_mount(self) -> None:
        await self._rebuild_form_rows()
        table = self.query_one("#materials-table", DataTable)
        table.cursor_type = "row"
        table.zebra_stripes = True
        table.add_columns("Material", "Unit Power", "Description")
        self.refresh_choices()

    async def reload_editor(self) -> None:
        await self._rebuild_form_rows()
        self.refresh_choices()

    def selection_kind(self) -> str:
        return "materials"

    def record_ids(self) -> list[str]:
        return self.repo.list_materials()

    def refresh_choices(self, keep_current: bool = True) -> None:
        values = self.record_ids()
        table = self.query_one("#materials-table", DataTable)
        filter_text = self.query_one("#materials-filter", Input).value
        query = filter_text.strip().lower()
        table.clear()
        self.filtered_material_ids = []
        for record_id in values:
            material = self.repo.get_material(record_id)
            haystack = " ".join(
                [
                    record_id,
                    material.name,
                    material.description,
                    f"{material.unit_power_kw_per_cm3_min:.4f}",
                    *material.tooling.keys(),
                ]
            ).lower()
            if query and query not in haystack:
                continue
            self.filtered_material_ids.append(record_id)
            table.add_row(*_material_row(material), key=record_id)
        if self.creating and self.current_id == self._draft_row_key():
            self.filtered_material_ids.append(self.current_id)
            table.add_row("(new)", "", "", key=self.current_id)
        if not values:
            self.current_id = None
            if not self.filtered_material_ids:
                return
        if self.creating:
            if self.current_id in self.filtered_material_ids:
                table.move_cursor(row=self.filtered_material_ids.index(self.current_id), column=0)
            return
        candidate = self.current_id if keep_current and self.current_id in values else values[0]
        self.current_id = candidate
        if candidate in self.filtered_material_ids:
            table.move_cursor(row=self.filtered_material_ids.index(candidate), column=0)
            self.load_record(candidate)
        elif self.filtered_material_ids:
            self.current_id = self.filtered_material_ids[0]
            table.move_cursor(row=0, column=0)
            self.load_record(self.current_id)

    def load_record(self, record_id: str) -> None:
        self._set_form(record_id, self.repo.get_material(record_id))

    async def load_blank(self, record_id: str, raw_name: str) -> None:
        self.query_one("#materials-record-id", Input).disabled = False
        self.query_one("#materials-record-id", Input).value = ""
        self.query_one("#materials-description", Input).value = ""
        self.query_one("#materials-unit-power", Input).value = ""
        for key in self.tool_material_keys:
            self.query_one(f"#materials-{key}-surface-min", Input).value = ""
            self.query_one(f"#materials-{key}-surface-max", Input).value = ""
            self.query_one(f"#materials-{key}-chip-min", Input).value = ""
            self.query_one(f"#materials-{key}-chip-max", Input).value = ""
        self.query_one("#materials-record-id", Input).focus()

    def perform_save(self, record_id: str, record: MaterialProfile) -> None:
        self.repo.save_material(record_id, record)

    def perform_delete(self, record_id: str) -> None:
        self.repo.delete_material(record_id)

    def perform_duplicate(self, source_id: str, new_id: str) -> None:
        self.repo.duplicate_material(source_id, new_id)

    def build_record(self) -> tuple[str, MaterialProfile]:
        record_id = self.query_one("#materials-record-id", Input).value.strip()
        tooling: dict[str, ToolingRecommendation] = {}
        for key in self.tool_material_keys:
            values = [self.query_one(f"#materials-{key}-{name}", Input).value.strip()
                      for name in ("surface-min", "surface-max", "chip-min", "chip-max")]
            if all(value in ("", "0", "0.0") for value in values):
                continue  # no data for this tool material (e.g. HSS not recommended)
            tooling[key] = ToolingRecommendation(
                surface_speed_m_min=Range(
                    _float(self.query_one(f"#materials-{key}-surface-min", Input).value, f"{key} surface minimum"),
                    _float(self.query_one(f"#materials-{key}-surface-max", Input).value, f"{key} surface maximum"),
                ),
                chipload_ratio=Range(
                    _float(self.query_one(f"#materials-{key}-chip-min", Input).value, f"{key} chipload minimum"),
                    _float(self.query_one(f"#materials-{key}-chip-max", Input).value, f"{key} chipload maximum"),
                ),
            )
        return record_id, MaterialProfile(
            name=record_id,
            description=self.query_one("#materials-description", Input).value,
            unit_power_kw_per_cm3_min=_float(self.query_one("#materials-unit-power", Input).value, "Unit power"),
            tooling=tooling,
            **_preserved(self.repo.get_material, record_id, ("chip_thickness_exponent",)),
        )

    async def _rebuild_form_rows(self) -> None:
        self.tool_material_keys = self.repo.tool_material_options()
        container = self.query_one("#materials-form", VerticalScroll)
        await container.remove_children()
        widgets = [
            Label("Record ID"),
            Input(id="materials-record-id", disabled=True),
            Label("Description"),
            Input(id="materials-description"),
            Label("Unit Power (kW/cm^3/min)"),
            Input(id="materials-unit-power"),
        ]
        for key in self.tool_material_keys:
            widgets.extend(
                [
                    Label(f"{key} Surface Speed Min"),
                    Input(id=f"materials-{key}-surface-min"),
                    Label(f"{key} Surface Speed Max"),
                    Input(id=f"materials-{key}-surface-max"),
                    Label(f"{key} Chipload Ratio Min"),
                    Input(id=f"materials-{key}-chip-min"),
                    Label(f"{key} Chipload Ratio Max"),
                    Input(id=f"materials-{key}-chip-max"),
                ]
            )
        await container.mount(*widgets)
        if self.current_id:
            self.load_record(self.current_id)

    def on_input_changed(self, event: Input.Changed) -> None:
        if event.input.id == "materials-filter":
            self.refresh_choices()
        elif event.input.id and event.input.id.startswith("materials-"):
            self._mark_dirty()

    def on_data_table_row_selected(self, event: DataTable.RowSelected) -> None:
        if event.data_table.id != "materials-table":
            return
        row = event.cursor_row
        if 0 <= row < len(self.filtered_material_ids):
            if self.filtered_material_ids[row] == self.current_id:
                return
            if not self.maybe_commit_current():
                self.refresh_choices()
                return
            self.current_id = self.filtered_material_ids[row]
            self.creating = self.current_id == self._draft_row_key()
            if self.creating:
                self.run_worker(self.load_blank(self.current_id, ""))
            else:
                self.load_record(self.current_id)

    def _set_form(self, record_id: str, material: MaterialProfile) -> None:
        self.query_one("#materials-record-id", Input).disabled = True
        self.query_one("#materials-record-id", Input).value = record_id
        self.query_one("#materials-description", Input).value = material.description
        self.query_one("#materials-unit-power", Input).value = str(material.unit_power_kw_per_cm3_min)
        for key in self.tool_material_keys:
            recommendation = material.tooling.get(key) or ToolingRecommendation(Range(0.0, 0.0), Range(0.0, 0.0))
            self.query_one(f"#materials-{key}-surface-min", Input).value = str(recommendation.surface_speed_m_min.minimum)
            self.query_one(f"#materials-{key}-surface-max", Input).value = str(recommendation.surface_speed_m_min.maximum)
            self.query_one(f"#materials-{key}-chip-min", Input).value = str(recommendation.chipload_ratio.minimum)
            self.query_one(f"#materials-{key}-chip-max", Input).value = str(recommendation.chipload_ratio.maximum)
        self._mark_clean()

    def is_blank_form(self) -> bool:
        if self.query_one("#materials-record-id", Input).value.strip():
            return False
        if self.query_one("#materials-description", Input).value.strip():
            return False
        if self.query_one("#materials-unit-power", Input).value.strip():
            return False
        for key in self.tool_material_keys:
            if any(
                self.query_one(selector, Input).value.strip()
                for selector in (
                    f"#materials-{key}-surface-min",
                    f"#materials-{key}-surface-max",
                    f"#materials-{key}-chip-min",
                    f"#materials-{key}-chip-max",
                )
            ):
                return False
        return True


class ToolFamilyEditor(BaseEditor):
    KIND = "tool_families"
    MANAGE_TITLE = "Tool Families"
    DRAFT_CREATE = True

    def __init__(self, repo: YamlRepository) -> None:
        super().__init__(repo)
        self.material_ids: list[str] = []
        self.filtered_family_ids: list[str] = []

    def compose(self) -> ComposeResult:
        with Vertical():
            yield Label(self.MANAGE_TITLE, classes="pane-title")
            yield Input(placeholder="Filter tool families...", id="tool_families-filter")
            yield DataTable(id="tool_families-table")
            with Horizontal(classes="button-row"):
                yield Button("New", id="tool_families-new")
                yield Button("Duplicate", id="tool_families-duplicate")
                yield Button("Delete", id="tool_families-delete", variant="error")
                yield Button("Save", id="tool_families-save", variant="primary")
                yield Button("Reset", id="tool_families-reset")
            yield Static("", id="tool_families-status")
            yield VerticalScroll(id="tool_families-form")

    async def on_mount(self) -> None:
        await self._rebuild_form_rows()
        table = self.query_one("#tool_families-table", DataTable)
        table.cursor_type = "row"
        table.zebra_stripes = True
        table.add_columns("Family", "Geometry", "Ball", "Description")
        self.refresh_choices()

    async def reload_editor(self) -> None:
        await self._rebuild_form_rows()
        self.refresh_choices()

    def selection_kind(self) -> str:
        return "tool_families"

    def record_ids(self) -> list[str]:
        return self.repo.list_tool_families()

    def refresh_choices(self, keep_current: bool = True) -> None:
        values = self.record_ids()
        table = self.query_one("#tool_families-table", DataTable)
        filter_text = self.query_one("#tool_families-filter", Input).value
        query = filter_text.strip().lower()
        table.clear()
        self.filtered_family_ids = []
        for record_id in values:
            family = self.repo.get_tool_family(record_id)
            haystack = " ".join(
                [
                    record_id,
                    family.name,
                    family.geometry,
                    family.description,
                    *family.material_adjustments.keys(),
                ]
            ).lower()
            if query and query not in haystack:
                continue
            self.filtered_family_ids.append(record_id)
            table.add_row(*_tool_family_row(family), key=record_id)
        if self.creating and self.current_id == self._draft_row_key():
            self.filtered_family_ids.append(self.current_id)
            table.add_row("(new)", "", "", "", key=self.current_id)
        if not values:
            self.current_id = None
            if not self.filtered_family_ids:
                return
        if self.creating:
            if self.current_id in self.filtered_family_ids:
                table.move_cursor(row=self.filtered_family_ids.index(self.current_id), column=0)
            return
        candidate = self.current_id if keep_current and self.current_id in values else values[0]
        self.current_id = candidate
        if candidate in self.filtered_family_ids:
            table.move_cursor(row=self.filtered_family_ids.index(candidate), column=0)
            self.load_record(candidate)
        elif self.filtered_family_ids:
            self.current_id = self.filtered_family_ids[0]
            table.move_cursor(row=0, column=0)
            self.load_record(self.current_id)

    def load_record(self, record_id: str) -> None:
        self._set_form(record_id, self.repo.get_tool_family(record_id))

    async def load_blank(self, record_id: str, raw_name: str) -> None:
        self.query_one("#tool_families-record-id", Input).disabled = False
        self.query_one("#tool_families-record-id", Input).value = ""
        self.query_one("#tool_families-description", Input).value = ""
        self.query_one("#tool_families-geometry", Input).value = "flat"
        self.query_one("#tool_families-ballnose", Checkbox).value = False
        for material_id in self.material_ids:
            self.query_one(f"#tool_families-{material_id}-surface-scale", Input).value = ""
            self.query_one(f"#tool_families-{material_id}-chipload-scale", Input).value = ""
        self.query_one("#tool_families-record-id", Input).focus()

    def perform_save(self, record_id: str, record: ToolFamilyProfile) -> None:
        self.repo.save_tool_family(record_id, record)

    def perform_delete(self, record_id: str) -> None:
        self.repo.delete_tool_family(record_id)

    def perform_duplicate(self, source_id: str, new_id: str) -> None:
        self.repo.duplicate_tool_family(source_id, new_id)

    def build_record(self) -> tuple[str, ToolFamilyProfile]:
        record_id = self.query_one("#tool_families-record-id", Input).value.strip()
        adjustments: dict[str, ToolMaterialAdjustment] = {}
        for material_id in self.material_ids:
            adjustments[material_id] = ToolMaterialAdjustment(
                surface_speed_scale=_float(self.query_one(f"#tool_families-{material_id}-surface-scale", Input).value, "surface speed scale"),
                chipload_scale=_float(self.query_one(f"#tool_families-{material_id}-chipload-scale", Input).value, "chipload scale"),
            )
        return record_id, ToolFamilyProfile(
            name=record_id,
            geometry=self.query_one("#tool_families-geometry", Input).value.strip() or "flat",
            ballnose=self.query_one("#tool_families-ballnose", Checkbox).value,
            description=self.query_one("#tool_families-description", Input).value,
            material_adjustments=adjustments,
        )

    async def _rebuild_form_rows(self) -> None:
        self.material_ids = self.repo.list_materials()
        container = self.query_one("#tool_families-form", VerticalScroll)
        await container.remove_children()
        widgets = [
            Label("Record ID"),
            Input(id="tool_families-record-id", disabled=True),
            Label("Description"),
            Input(id="tool_families-description"),
            Label("Geometry"),
            Input(id="tool_families-geometry"),
            Checkbox("Ballnose geometry", id="tool_families-ballnose"),
        ]
        for material_id in self.material_ids:
            widgets.extend(
                [
                    Label(f"{material_id} Surface Speed Scale"),
                    Input(id=f"tool_families-{material_id}-surface-scale"),
                    Label(f"{material_id} Chipload Scale"),
                    Input(id=f"tool_families-{material_id}-chipload-scale"),
                ]
            )
        await container.mount(*widgets)
        if self.current_id:
            self.load_record(self.current_id)

    def on_input_changed(self, event: Input.Changed) -> None:
        if event.input.id == "tool_families-filter":
            self.refresh_choices()
        elif event.input.id and event.input.id.startswith("tool_families-"):
            self._mark_dirty()

    def on_data_table_row_selected(self, event: DataTable.RowSelected) -> None:
        if event.data_table.id != "tool_families-table":
            return
        row = event.cursor_row
        if 0 <= row < len(self.filtered_family_ids):
            if self.filtered_family_ids[row] == self.current_id:
                return
            if not self.maybe_commit_current():
                self.refresh_choices()
                return
            self.current_id = self.filtered_family_ids[row]
            self.creating = self.current_id == self._draft_row_key()
            if self.creating:
                self.run_worker(self.load_blank(self.current_id, ""))
            else:
                self.load_record(self.current_id)

    def _set_form(self, record_id: str, family: ToolFamilyProfile) -> None:
        self.query_one("#tool_families-record-id", Input).disabled = True
        self.query_one("#tool_families-record-id", Input).value = record_id
        self.query_one("#tool_families-description", Input).value = family.description
        self.query_one("#tool_families-geometry", Input).value = family.geometry
        self.query_one("#tool_families-ballnose", Checkbox).value = family.ballnose
        for material_id in self.material_ids:
            adjustment = family.material_adjustments.get(material_id, ToolMaterialAdjustment())
            self.query_one(f"#tool_families-{material_id}-surface-scale", Input).value = str(adjustment.surface_speed_scale)
            self.query_one(f"#tool_families-{material_id}-chipload-scale", Input).value = str(adjustment.chipload_scale)
        self._mark_clean()

    def is_blank_form(self) -> bool:
        if self.query_one("#tool_families-record-id", Input).value.strip():
            return False
        if self.query_one("#tool_families-description", Input).value.strip():
            return False
        if self.query_one("#tool_families-geometry", Input).value.strip() not in {"", "flat"}:
            return False
        if self.query_one("#tool_families-ballnose", Checkbox).value:
            return False
        for material_id in self.material_ids:
            if any(
                self.query_one(selector, Input).value.strip()
                for selector in (
                    f"#tool_families-{material_id}-surface-scale",
                    f"#tool_families-{material_id}-chipload-scale",
                )
            ):
                return False
        return True


class ToolEditor(BaseEditor):
    KIND = "tools"
    MANAGE_TITLE = "Tools"
    DRAFT_CREATE = True

    def __init__(self, repo: YamlRepository) -> None:
        super().__init__(repo)
        self.material_ids: list[str] = []
        self.filtered_tool_ids: list[str] = []

    def compose(self) -> ComposeResult:
        with Vertical():
            yield Label(self.MANAGE_TITLE, classes="pane-title")
            yield Input(placeholder="Filter tools...", id="tools-filter")
            yield DataTable(id="tools-table")
            with Horizontal(classes="button-row"):
                yield Button("New", id="tools-new")
                yield Button("Duplicate", id="tools-duplicate")
                yield Button("Delete", id="tools-delete", variant="error")
                yield Button("Save", id="tools-save", variant="primary")
                yield Button("Reset", id="tools-reset")
            yield Static("", id="tools-status")
            yield VerticalScroll(id="tools-form")

    async def on_mount(self) -> None:
        await self._rebuild_form_rows()
        table = self.query_one("#tools-table", DataTable)
        table.cursor_type = "row"
        table.zebra_stripes = True
        table.add_columns("Tool", "Name", "Dia (mm)", "Flutes", "Family", "Status")
        self.refresh_choices()

    async def reload_editor(self) -> None:
        await self._rebuild_form_rows()
        self.refresh_choices()

    def selection_kind(self) -> str:
        return "tools"

    def record_ids(self) -> list[str]:
        return self.repo.list_tools()

    def refresh_choices(self, keep_current: bool = True) -> None:
        values = self.record_ids()
        table = self.query_one("#tools-table", DataTable)
        filter_text = self.query_one("#tools-filter", Input).value
        query = filter_text.strip().lower()
        table.clear()
        self.filtered_tool_ids = []
        for record_id in values:
            tool = self.repo.get_tool(record_id)
            haystack = " ".join(
                [
                    record_id,
                    _tool_number_text(tool),
                    _tool_name(tool),
                    tool.family,
                    tool.status,
                    tool.manufacturer,
                    tool.product_name,
                    tool.tool_material,
                    f"{tool.diameter_mm:.3f}",
                    str(tool.flutes),
                ]
            ).lower()
            if query and query not in haystack:
                continue
            self.filtered_tool_ids.append(record_id)
            table.add_row(*_tool_row(record_id, tool), key=record_id)
        if self.creating and self.current_id == self._draft_row_key():
            self.filtered_tool_ids.append(self.current_id)
            table.add_row("(new)", "New Tool", "", "", "", "", key=self.current_id)
        if not values:
            self.current_id = None
            if not self.filtered_tool_ids:
                return
        if self.creating:
            if self.current_id in self.filtered_tool_ids:
                table.move_cursor(row=self.filtered_tool_ids.index(self.current_id), column=0)
            return
        candidate = self.current_id if keep_current and self.current_id in values else values[0]
        self.current_id = candidate
        if candidate in self.filtered_tool_ids:
            table.move_cursor(row=self.filtered_tool_ids.index(candidate), column=0)
            self.load_record(candidate)
        elif self.filtered_tool_ids:
            self.current_id = self.filtered_tool_ids[0]
            table.move_cursor(row=0, column=0)
            self.load_record(self.current_id)

    def load_record(self, record_id: str) -> None:
        self._set_form(record_id, self.repo.get_tool(record_id))

    async def load_blank(self, record_id: str, raw_name: str) -> None:
        self.query_one("#tools-record-id", Input).value = ""
        self.query_one("#tools-name", Input).value = raw_name
        self.query_one("#tools-description", Input).value = ""
        families = self.repo.list_tool_families()
        family_select = self.query_one("#tools-family", Select)
        family_select.set_options(_select_options(families))
        family_select.value = families[0] if families else Select.BLANK
        self.query_one("#tools-status", Input).value = "draft"
        self.query_one("#tools-manufacturer", Input).value = ""
        self.query_one("#tools-product-name", Input).value = ""
        self.query_one("#tools-product-url", Input).value = ""
        self.query_one("#tools-coating", Input).value = ""
        materials = self.repo.tool_material_options()
        self.query_one("#tools-tool-material", Input).value = materials[0] if materials else ""
        self.query_one("#tools-tool-number", Input).value = ""
        self.query_one("#tools-source-label", Input).value = ""
        self.query_one("#tools-diameter", Input).value = ""
        self.query_one("#tools-flutes", Input).value = ""
        self.query_one("#tools-stickout", Input).value = ""
        self.query_one("#tools-flute-length", Input).value = ""
        self.query_one("#tools-helix", Input).value = "30"
        self.query_one("#tools-modulus", Input).value = ""
        self.query_one("#tools-ballnose", Checkbox).value = False
        self.query_one("#tools-deflection", Input).value = "0.0254"
        self.query_one("#tools-tags", Input).value = ""
        self.query_one("#tools-notes", Input).value = ""
        for material_id in self.material_ids:
            self.query_one(f"#tools-{material_id}-surface-scale", Input).value = ""
            self.query_one(f"#tools-{material_id}-chipload-scale", Input).value = ""
            self.query_one(f"#tools-{material_id}-surface-min", Input).value = ""
            self.query_one(f"#tools-{material_id}-surface-max", Input).value = ""
            self.query_one(f"#tools-{material_id}-chip-min", Input).value = ""
            self.query_one(f"#tools-{material_id}-chip-max", Input).value = ""
        self.set_status("Draft tool created. Fill in name, family, tool material, diameter, flutes, and stickout.")
        self.query_one("#tools-name", Input).focus()

    def perform_save(self, record_id: str, record: ToolProfile) -> None:
        self.repo.save_tool(record_id, record)

    def perform_delete(self, record_id: str) -> None:
        self.repo.delete_tool(record_id)

    def perform_duplicate(self, source_id: str, new_id: str) -> None:
        self.repo.duplicate_tool(source_id, new_id)

    def build_record(self) -> tuple[str, ToolProfile]:
        record_id = self.query_one("#tools-record-id", Input).value.strip()
        if self.creating and not record_id:
            record_id = self.repo.slugify(self.query_one("#tools-name", Input).value.strip())
        adjustments: dict[str, ToolMaterialAdjustment] = {}
        overrides: dict[str, ToolMaterialOverride] = {}
        for material_id in self.material_ids:
            adjustments[material_id] = ToolMaterialAdjustment(
                surface_speed_scale=_float(self.query_one(f"#tools-{material_id}-surface-scale", Input).value or "1.0", "surface speed scale"),
                chipload_scale=_float(self.query_one(f"#tools-{material_id}-chipload-scale", Input).value or "1.0", "chipload scale"),
            )
            surface_min = _optional_float(self.query_one(f"#tools-{material_id}-surface-min", Input).value)
            surface_max = _optional_float(self.query_one(f"#tools-{material_id}-surface-max", Input).value)
            chip_min = _optional_float(self.query_one(f"#tools-{material_id}-chip-min", Input).value)
            chip_max = _optional_float(self.query_one(f"#tools-{material_id}-chip-max", Input).value)
            if surface_min is not None or surface_max is not None or chip_min is not None or chip_max is not None:
                if None in {surface_min, surface_max} and (surface_min is not None or surface_max is not None):
                    raise ValueError(f"{material_id} surface override requires both min and max")
                if None in {chip_min, chip_max} and (chip_min is not None or chip_max is not None):
                    raise ValueError(f"{material_id} chipload override requires both min and max")
                overrides[material_id] = ToolMaterialOverride(
                    surface_speed_m_min=(None if surface_min is None else Range(surface_min, surface_max)),
                    chipload_mm=(None if chip_min is None else Range(chip_min, chip_max)),
                )
        tool = ToolProfile(
            name=self.query_one("#tools-name", Input).value.strip(),
            description=self.query_one("#tools-description", Input).value,
            tool_material=self.query_one("#tools-tool-material", Input).value.strip().lower(),
            diameter_mm=_float(self.query_one("#tools-diameter", Input).value, "Diameter"),
            flutes=_int(self.query_one("#tools-flutes", Input).value, "Flutes"),
            stickout_mm=_float(self.query_one("#tools-stickout", Input).value, "Stickout"),
            flute_length_mm=_optional_float(self.query_one("#tools-flute-length", Input).value),
            helix_angle_deg=_float(self.query_one("#tools-helix", Input).value, "Helix angle"),
            modulus_gpa=_optional_float(self.query_one("#tools-modulus", Input).value),
            ballnose=self.query_one("#tools-ballnose", Checkbox).value,
            max_deflection_mm=_float(self.query_one("#tools-deflection", Input).value, "Max deflection"),
            tool_id=record_id,
            tool_number=(None if not self.query_one("#tools-tool-number", Input).value.strip() else _int(self.query_one("#tools-tool-number", Input).value, "Tool number")),
            family=("" if self.query_one("#tools-family", Select).value == Select.BLANK else str(self.query_one("#tools-family", Select).value).strip()),
            status=self.query_one("#tools-status", Input).value.strip() or "draft",
            manufacturer=self.query_one("#tools-manufacturer", Input).value.strip(),
            product_name=self.query_one("#tools-product-name", Input).value.strip(),
            product_url=self.query_one("#tools-product-url", Input).value.strip(),
            coating=self.query_one("#tools-coating", Input).value.strip(),
            source_label=self.query_one("#tools-source-label", Input).value.strip(),
            notes=self.query_one("#tools-notes", Input).value,
            tags=tuple(tag.strip() for tag in self.query_one("#tools-tags", Input).value.split(",") if tag.strip()),
            material_adjustments=adjustments,
            material_overrides=overrides,
        )

        if not self.creating and self.current_id:
            original = self.repo.get_tool(self.current_id)
            sources = dict(original.geometry_sources)
            for name in ("diameter_mm", "stickout_mm", "flute_length_mm", "helix_angle_deg"):
                if getattr(tool, name) != getattr(original, name):
                    sources.pop(name, None)
                    if getattr(tool, name) is not None:
                        sources[name] = GeometrySource(f"tool_editor.{name}", "explicit",
                                                       "degrees" if name.endswith("_deg") else "mm")
            tool = replace(tool, corner_radius_mm=original.corner_radius_mm,
                           tip_diameter_mm=original.tip_diameter_mm,
                           included_angle_deg=original.included_angle_deg,
                           geometry_sources=sources)
        return record_id, tool

    async def _rebuild_form_rows(self) -> None:
        self.material_ids = self.repo.list_materials()
        container = self.query_one("#tools-form", VerticalScroll)
        await container.remove_children()
        widgets = [
            Label("Name"),
            Input(id="tools-name"),
            Label("Description"),
            Input(id="tools-description"),
            Label("Tool ID"),
            Input(id="tools-record-id", disabled=True, placeholder="Auto-generated from name"),
            Label("Family"),
            Select(options=_select_options(self.repo.list_tool_families()), allow_blank=True, id="tools-family"),
            Label("Status"),
            Input(id="tools-status"),
            Label("Manufacturer"),
            Input(id="tools-manufacturer", suggester=SuggestFromList(self.repo.manufacturer_options(), case_sensitive=False)),
            Label("Product Name"),
            Input(id="tools-product-name"),
            Label("Product URL"),
            Input(id="tools-product-url"),
            Label("Coating"),
            Input(id="tools-coating", suggester=SuggestFromList(self.repo.coating_options(), case_sensitive=False)),
            Label("Tool Material"),
            Input(id="tools-tool-material", suggester=SuggestFromList(self.repo.tool_material_options(), case_sensitive=False)),
            Label("Tool Number"),
            Input(id="tools-tool-number"),
            Label("Source Label"),
            Input(id="tools-source-label"),
            Label("Diameter (mm)"),
            Input(id="tools-diameter"),
            Label("Flutes"),
            Input(id="tools-flutes"),
            Label("Stickout (mm)"),
            Input(id="tools-stickout"),
            Label("Flute Length (mm)"),
            Input(id="tools-flute-length"),
            Label("Helix Angle (deg)"),
            Input(id="tools-helix"),
            Label("Modulus (GPa)"),
            Input(id="tools-modulus"),
            Checkbox("Ballnose", id="tools-ballnose"),
            Label("Max Deflection (mm)"),
            Input(id="tools-deflection"),
            Label("Tags (comma separated)"),
            Input(id="tools-tags"),
            Label("Notes"),
            Input(id="tools-notes"),
        ]
        for material_id in self.material_ids:
            widgets.extend(
                [
                    Label(f"{material_id} Surface Scale"),
                    Input(id=f"tools-{material_id}-surface-scale"),
                    Label(f"{material_id} Chipload Scale"),
                    Input(id=f"tools-{material_id}-chipload-scale"),
                    Label(f"{material_id} Surface Override Min"),
                    Input(id=f"tools-{material_id}-surface-min"),
                    Label(f"{material_id} Surface Override Max"),
                    Input(id=f"tools-{material_id}-surface-max"),
                    Label(f"{material_id} Chipload Override Min"),
                    Input(id=f"tools-{material_id}-chip-min"),
                    Label(f"{material_id} Chipload Override Max"),
                    Input(id=f"tools-{material_id}-chip-max"),
                ]
            )
        await container.mount(*widgets)
        if self.current_id:
            self.load_record(self.current_id)

    def on_input_changed(self, event: Input.Changed) -> None:
        if event.input.id == "tools-filter":
            self.refresh_choices()
        elif event.input.id and event.input.id.startswith("tools-"):
            self._mark_dirty()

    def on_select_changed(self, event: Select.Changed) -> None:
        if event.select.id == "tools-family":
            self._mark_dirty()

    def on_data_table_row_selected(self, event: DataTable.RowSelected) -> None:
        if event.data_table.id != "tools-table":
            return
        row = event.cursor_row
        if 0 <= row < len(self.filtered_tool_ids):
            if self.filtered_tool_ids[row] == self.current_id:
                return
            if not self.maybe_commit_current():
                self.refresh_choices()
                return
            self.current_id = self.filtered_tool_ids[row]
            self.creating = self.current_id == self._draft_row_key()
            if self.creating:
                self.run_worker(self.load_blank(self.current_id, ""))
            else:
                self.load_record(self.current_id)

    def _set_form(self, record_id: str, tool: ToolProfile) -> None:
        self.query_one("#tools-record-id", Input).disabled = True
        self.query_one("#tools-record-id", Input).value = record_id
        self.query_one("#tools-name", Input).value = tool.name
        self.query_one("#tools-description", Input).value = tool.description
        family_select = self.query_one("#tools-family", Select)
        families = self.repo.list_tool_families()
        family_select.set_options(_select_options(families))
        family_select.value = tool.family if tool.family in families else Select.BLANK
        self.query_one("#tools-status", Input).value = tool.status
        self.query_one("#tools-manufacturer", Input).value = tool.manufacturer
        self.query_one("#tools-product-name", Input).value = tool.product_name
        self.query_one("#tools-product-url", Input).value = tool.product_url
        self.query_one("#tools-coating", Input).value = tool.coating
        self.query_one("#tools-tool-material", Input).value = tool.tool_material
        self.query_one("#tools-tool-number", Input).value = "" if tool.tool_number is None else str(tool.tool_number)
        self.query_one("#tools-source-label", Input).value = tool.source_label
        self.query_one("#tools-diameter", Input).value = str(tool.diameter_mm)
        self.query_one("#tools-flutes", Input).value = str(tool.flutes)
        self.query_one("#tools-stickout", Input).value = str(tool.stickout_mm)
        self.query_one("#tools-flute-length", Input).value = "" if tool.flute_length_mm is None else str(tool.flute_length_mm)
        self.query_one("#tools-helix", Input).value = str(tool.helix_angle_deg)
        self.query_one("#tools-modulus", Input).value = "" if tool.modulus_gpa is None else str(tool.modulus_gpa)
        self.query_one("#tools-ballnose", Checkbox).value = tool.ballnose
        self.query_one("#tools-deflection", Input).value = str(tool.max_deflection_mm)
        self.query_one("#tools-tags", Input).value = ", ".join(tool.tags)
        self.query_one("#tools-notes", Input).value = tool.notes
        for material_id in self.material_ids:
            adjustment = tool.material_adjustments.get(material_id, ToolMaterialAdjustment())
            override = tool.material_overrides.get(material_id, ToolMaterialOverride())
            self.query_one(f"#tools-{material_id}-surface-scale", Input).value = str(adjustment.surface_speed_scale)
            self.query_one(f"#tools-{material_id}-chipload-scale", Input).value = str(adjustment.chipload_scale)
            self.query_one(f"#tools-{material_id}-surface-min", Input).value = "" if override.surface_speed_m_min is None else str(override.surface_speed_m_min.minimum)
            self.query_one(f"#tools-{material_id}-surface-max", Input).value = "" if override.surface_speed_m_min is None else str(override.surface_speed_m_min.maximum)
            self.query_one(f"#tools-{material_id}-chip-min", Input).value = "" if override.chipload_mm is None else str(override.chipload_mm.minimum)
            self.query_one(f"#tools-{material_id}-chip-max", Input).value = "" if override.chipload_mm is None else str(override.chipload_mm.maximum)
        self._mark_clean()

    def is_blank_form(self) -> bool:
        if self.query_one("#tools-record-id", Input).value.strip():
            return False
        for selector in (
            "#tools-name",
            "#tools-description",
            "#tools-manufacturer",
            "#tools-product-name",
            "#tools-product-url",
            "#tools-coating",
            "#tools-tool-number",
            "#tools-source-label",
            "#tools-diameter",
            "#tools-flutes",
            "#tools-stickout",
            "#tools-flute-length",
            "#tools-modulus",
            "#tools-tags",
            "#tools-notes",
        ):
            if self.query_one(selector, Input).value.strip():
                return False
        for material_id in self.material_ids:
            if any(
                self.query_one(selector, Input).value.strip()
                for selector in (
                    f"#tools-{material_id}-surface-scale",
                    f"#tools-{material_id}-chipload-scale",
                    f"#tools-{material_id}-surface-min",
                    f"#tools-{material_id}-surface-max",
                    f"#tools-{material_id}-chip-min",
                    f"#tools-{material_id}-chip-max",
                )
            ):
                return False
        return True


class MymillFeedsTui(App[None]):
    CSS = """
    Screen {
      background: $background;
      color: $text;
    }
    .pane-title {
      text-style: bold;
      color: $accent;
      margin-bottom: 1;
    }
    #calculator-layout {
      height: 1fr;
    }
    #calculator-selectors {
      width: 28;
      padding: 1;
      border-right: solid $panel;
    }
    #calculator-inputs, #calculator-results {
      width: 1fr;
      padding: 1 2;
    }
    .button-row {
      height: auto;
      margin: 1 0;
    }
    Select, Input, Button, Checkbox {
      margin-bottom: 1;
    }
    TabPane {
      padding: 0 1;
    }
    """

    BINDINGS = [
        ("q", "quit", "Quit"),
        ("m", "pick_machine", "Machine"),
        ("t", "pick_tool", "Tool"),
        ("r", "pick_material", "Material"),
        ("c", "pick_strategy", "Mode"),
        ("ctrl+d", "restore_defaults", "Restore defaults"),
        ("ctrl+1", "open_calculator", "Calculator"),
        ("ctrl+2", "open_tools", "Tools"),
        ("ctrl+3", "open_machines", "Machines"),
        ("ctrl+4", "open_materials", "Materials"),
        ("ctrl+5", "open_families", "Families"),
    ]

    def __init__(self, repo: YamlRepository | None = None, session: SessionState | None = None, session_path=None) -> None:
        super().__init__()
        self.repo = repo or YamlRepository()
        self.session_path = session_path or default_session_path()
        self.session = session or load_session(self.session_path)
        self._dirty_tabs: set[str] = set()

    def compose(self) -> ComposeResult:
        yield Header(show_clock=True)
        with TabbedContent(initial="calculator", id="main-tabs"):
            with TabPane("Calculator", id="calculator"):
                yield CalculatorPane(self.repo, self.session)
            with TabPane("Tools", id="tools"):
                yield ToolEditor(self.repo)
            with TabPane("Machines", id="machines"):
                yield MachineEditor(self.repo)
            with TabPane("Materials", id="materials"):
                yield MaterialEditor(self.repo)
            with TabPane("Families", id="families"):
                yield ToolFamilyEditor(self.repo)
        yield Footer()

    def open_tab(self, tab_id: str) -> None:
        self.query_one("#main-tabs", TabbedContent).active = tab_id
        self._refresh_dirty_tab(tab_id)

    def on_tabbed_content_tab_activated(self, event: TabbedContent.TabActivated) -> None:
        del event
        try:
            active = self.query_one("#main-tabs", TabbedContent).active
        except Exception:  # noqa: BLE001
            return
        self._refresh_dirty_tab(active)

    def action_open_calculator(self) -> None:
        self.open_tab("calculator")

    def action_open_tools(self) -> None:
        self.open_tab("tools")

    def action_open_machines(self) -> None:
        self.open_tab("machines")

    def action_open_materials(self) -> None:
        self.open_tab("materials")

    def action_open_families(self) -> None:
        self.open_tab("families")

    def action_pick_machine(self) -> None:
        self.open_tab("calculator")
        self.run_worker(self.query_one(CalculatorPane)._pick_machine())

    def action_pick_tool(self) -> None:
        self.open_tab("calculator")
        self.run_worker(self.query_one(CalculatorPane)._pick_tool())

    def action_pick_material(self) -> None:
        self.open_tab("calculator")
        self.run_worker(self.query_one(CalculatorPane)._pick_material())

    def action_pick_strategy(self) -> None:
        self.open_tab("calculator")
        self.run_worker(self.query_one(CalculatorPane)._pick_strategy())

    def action_restore_defaults(self) -> None:
        self.open_tab("calculator")
        self.query_one(CalculatorPane)._restore_defaults()

    def refresh_catalog_views(self, exclude: str | None = None) -> None:
        self.query_one(CalculatorPane).refresh_catalogs()
        if exclude != "machines":
            self.query_one(MachineEditor).refresh_choices()
        if exclude == "materials":
            self.query_one(ToolFamilyEditor).refresh_choices()
            self.query_one(ToolEditor).refresh_choices()
            self._dirty_tabs.update({"tools", "families"})
        elif exclude == "tool_families":
            self.query_one(ToolEditor).refresh_choices()
            self.query_one(MaterialEditor).refresh_choices()
        elif exclude == "tools":
            self.query_one(MaterialEditor).refresh_choices()
            self.query_one(ToolFamilyEditor).refresh_choices()
        else:
            self.query_one(MaterialEditor).refresh_choices()
            self.query_one(ToolFamilyEditor).refresh_choices()
            self.query_one(ToolEditor).refresh_choices()

    def save_session_state(self, session: SessionState) -> None:
        save_session(session, self.session_path)

    def _refresh_dirty_tab(self, tab_id: str | None) -> None:
        if tab_id not in self._dirty_tabs:
            return
        if tab_id == "tools":
            self._dirty_tabs.remove("tools")
            self.run_worker(self.query_one(ToolEditor).reload_editor(), exclusive=True, group="tools-reload")
        elif tab_id == "families":
            self._dirty_tabs.remove("families")
            self.run_worker(self.query_one(ToolFamilyEditor).reload_editor(), exclusive=True, group="families-reload")


def main() -> None:
    MymillFeedsTui().run()


if __name__ == "__main__":
    main()
