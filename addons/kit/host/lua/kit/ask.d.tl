local flow = require("kui.flow")
local kit = require("kit.ui")
local record ask
  record Choice
    id: string
    label: string
    variant: kit.Variant
  end
  -- Overloads accept structurally wider tables. Explicit nil fields keep
  -- an inline text page from also declaring choices or a timer.
  record Options
    delay: nil
    field: nil
    title: string
    detail: string
    dismiss: string
    choices: {Choice}
  end
  record Progress
    choices: nil
    field: nil
    title: string
    detail: string
    dismiss: string
    delay: number
  end
  record Page
    field: nil
    title: string
    detail: string
    dismiss: string
    choices: {Choice}
    delay: number
  end
  record FieldPage
    choices: nil
    delay: nil
    title: string
    detail: string
    dismiss: string
    field: string
    submit: string
    value: string
    problem: string
    mono: boolean
  end
  record Confirmation
    title: string
    detail: string
    accept: string
    decline: string
  end
  record Input
    title: string
    detail: string
    dismiss: string
    field: string
    submit: string
    value: string
    -- Return a problem (nil on success) and optionally normalized text.
    validate: function(string): string
  end
  record NumberField
    title: string
    detail: string
    dismiss: string
    field: string
    submit: string
    value: string | number
    min: number
    max: number
    error: string
    validate: function(number): string
  end
  action: function(run: function(any)): flow.Component
  launcher: function(props: {string:any}, start: {string:any}): kui.Node
  dialog: function(page: Page, reply: flow.Reply, edit: {string:any}, key: integer): kui.Node
  dialog: function(page: Options, reply: flow.Reply, edit: {string:any}, key: integer): kui.Node
  dialog: function(page: Progress, reply: flow.Reply, edit: {string:any}, key: integer): kui.Node
  dialog: function(page: FieldPage, reply: flow.Reply, edit: {string:any}, key: integer): kui.Node
  validate: function(page: Page): {string:boolean}
  validate: function(page: Options): {string:boolean}
  validate: function(page: Progress): {string:boolean}
  validate: function(page: FieldPage): {string:boolean}
  input: function(spec: Input): string
  number: function(spec: NumberField): number
  parse_number: function(spec: NumberField, text: string): number, string
  confirm: function(spec: Confirmation): boolean
  choice: function(page: Options): string
  progress: function(page: Progress)
  -- Returns a choice ID, or nil when the delay in milliseconds elapses.
  countdown: function(page: Page): string
end
return ask
