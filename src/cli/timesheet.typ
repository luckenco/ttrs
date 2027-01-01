#let sheet = json("sheet.json")
#let rule = 0.5pt
// Give long identifiers soft wrap points, without treating user text as markup.
#let wrap(s) = s.replace(regex("\\S{22}"), m => m.text + "\u{200b}")
#let reference = sheet.number.replace(regex("\\s+"), " ").clusters()
#let short-reference = if reference.len() > 60 {
  reference.slice(0, 59).join() + "…"
} else { reference.join() }
#let rows = sheet.rows
#let first = rows.first()
#let same-terms = rows.all(r => r.project == first.project and r.agreement == first.agreement)
#let same-zone = rows.all(r => r.timezone == first.timezone)

#set document(title: "Timesheet - " + sheet.client + " - " + sheet.period)
#set text(font: ("New Computer Modern Mono", "DejaVu Sans Mono"), size: 11pt)
#set par(leading: 0.55em)
#set page(
  "a4",
  margin: (x: 18mm, top: 21mm, bottom: 22mm),
  header: context if counter(page).get().first() > 1 {
    set text(size: 9pt)
    grid(columns: (1fr, auto), column-gutter: 1em,
      strong(sheet.client), [Timesheet / #sheet.period])
  },
  footer: context {
    set text(size: 9pt)
    grid(columns: (1fr, auto), short-reference, [Page #counter(page).display("1 / 1", both: true)])
  },
)

#grid(
  columns: (1fr, 56%), column-gutter: 2em,
  if sheet.sender.len() > 0 {
    strong(sheet.sender.first())
    for item in sheet.sender.slice(1) { linebreak(); item }
  } else {
    text(size: 15pt, weight: "bold")[Timesheet]
  },
  box(width: 100%, stroke: rule, inset: 8pt)[
    #grid(columns: (auto, 1fr), gutter: 0.65em,
      [Reference:], wrap(short-reference),
      [Period:], sheet.period,
      [Issued:], sheet.issued,
    )
  ],
)
#v(1em)
Prepared for: \
*#wrap(sheet.client)*
#for item in sheet.address { linebreak(); item }

#v(0.7em)
#grid(
  columns: (auto, 1fr), gutter: 0.45em,
  ..if same-terms { ([Project:], wrap(first.project), [Agreement:], wrap(first.agreement)) } else { () },
  [Timezone:], if same-zone { first.timezone } else { [Local to each project] },
)
#v(1em)
#align(center)[*Timesheet / #sheet.period*]

#set text(size: 9.5pt)
#let double-rule = stack(dir: ttb, spacing: 2.5pt,
  line(length: 100%, stroke: rule), line(length: 100%, stroke: rule))

#let paragraphs(scope) = {
  let s = scope.replace(regex("\\s+"), " ")
  if s.len() <= 600 { return (s,) }
  // Prefer a space at the boundary, but still handle an unbroken identifier.
  s.matches(regex(".{1,600}(?: |$)|.{600}")).map(m => m.text)
}
#let cells = ()
#for (i, row) in rows.enumerate() {
  // Even a page-sized note can flow in bounded pieces. Only the first has hours.
  let parts = paragraphs(row.scope)
  for (j, part) in parts.enumerate() {
    let last = i == rows.len() - 1 and j == parts.len() - 1
    let description = [
      #if j == 0 and not same-terms {
        text(size: 8.5pt, weight: "bold")[#wrap(row.project) / #wrap(row.agreement)]
        if not same-zone { [ (#row.timezone)] }
        linebreak()
      }
      #wrap(part)
    ]
    // Span the summary with the last row's number so they move as a unit.
    cells.push(table.cell(rowspan: if last { 2 } else { 1 }, breakable: false, str(i + 1)))
    if j == 0 {
      cells += (row.date.slice(5), description, row.from, row.to, row.duration)
    } else {
      cells += ([cont.], description, [], [], [])
    }
  }
}
#table(
  columns: (3.3em, 4.3em, 1fr, 4.5em, 4.5em, 4.9em),
  align: (left, left, left, right, right, right),
  stroke: none, inset: (x: 2pt, y: 5pt),
  table.header(
    [\#], [MM-DD], [Description], [From], [To], [Hours],
    table.hline(stroke: rule),
  ),
  ..cells,
  table.cell(colspan: 5, inset: (top: 4pt), align: left)[
    #line(length: 100%, stroke: rule)
    #grid(columns: (1fr, auto), align: right, gutter: 0.6em,
      [Total time], sheet.total, [Average per working day], sheet.average)
    #double-rule
    #grid(columns: (1fr, auto), align: (left + horizon, right + horizon),
      text(size: 8pt)[Monthly total rounded to the nearest half hour.],
      [*Billable time #sheet.billable*])
  ],
)
