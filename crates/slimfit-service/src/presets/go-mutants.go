// The Go preset's mutants command, driven as slimfit drives cargo-mutants
// (ADR 0006-0008, 0018). Standard library only: it parses the files a
// diff adds lines to and lists, on those lines, the token swaps the
// preset's earlier tool made by default (arithmetic, comparison boundary
// and negation, ++/--, unary minus), each named as cargo-mutants names a mutant,
// `<file>:<line>:<column>: replace <old> with <new> in <function>`.
// `--list --json` prints them in cargo-mutants' list shape, each with its
// function's span. Otherwise the listed mutants a `-F` (an anchored
// regular expression) names run, one at a time, through `go test
// -overlay`, so the tree is never written: first a build of the mutant's
// package (one that fails is unviable), then its tests, only those the
// plan slimfit names in `$SLIMFIT_SELECT` gives the mutant's function
// (ADR 0007), in one `go test` of each package they are in, under the sum
// of their timeouts; every test of the suite (`./...`) where the plan does
// not know. slimfit stands before `go` on PATH, so
// that run fails only for a test that passes without the overlay
// (src/select/go.rs). Their outcomes go to `--output` in
// cargo-mutants' outcomes.json shape.
// Usage: go-mutants --output <file> --in-diff <diff> [--list --json] [-F <re>]...
package main

import (
	"bufio"
	"encoding/json"
	"fmt"
	"go/ast"
	"go/parser"
	"go/token"
	"os"
	"os/exec"
	"path/filepath"
	"regexp"
	"sort"
	"strconv"
	"strings"
)

type pos struct {
	Line   int `json:"line"`
	Column int `json:"column,omitempty"`
}

type span struct {
	Start pos `json:"start"`
	End   pos `json:"end"`
}

type function struct {
	Name string `json:"function_name"`
	Span *span  `json:"span,omitempty"`
}

type mutant struct {
	Name        string   `json:"name"`
	File        string   `json:"file"`
	Span        span     `json:"span"`
	Function    function `json:"function"`
	Replacement string   `json:"replacement"`
	Genre       string   `json:"genre"`
	offset      int
	old         string
}

// The swaps, by the token each replaces.
var binary = map[token.Token][]token.Token{
	token.ADD: {token.SUB},
	token.SUB: {token.ADD},
	token.MUL: {token.QUO},
	token.QUO: {token.MUL},
	token.REM: {token.MUL},
	token.LSS: {token.LEQ, token.GEQ},
	token.LEQ: {token.LSS, token.GTR},
	token.GTR: {token.GEQ, token.LEQ},
	token.GEQ: {token.GTR, token.LSS},
	token.EQL: {token.NEQ},
	token.NEQ: {token.EQL},
}

var incDec = map[token.Token]token.Token{token.INC: token.DEC, token.DEC: token.INC}

// The lines a unified diff adds, per file.
func added(diff string) map[string]map[int]bool {
	out := map[string]map[int]bool{}
	file, at := "", 0
	for _, line := range strings.Split(diff, "\n") {
		switch {
		case strings.HasPrefix(line, "+++ "):
			file = strings.TrimPrefix(line[4:], "b/")
		case strings.HasPrefix(line, "@@ "):
			plus := strings.SplitN(strings.SplitN(line, " +", 2)[1], " ", 2)[0]
			at, _ = strconv.Atoi(strings.SplitN(plus, ",", 2)[0])
		case strings.HasPrefix(line, "+"):
			if out[file] == nil {
				out[file] = map[int]bool{}
			}
			out[file][at] = true
			at++
		case strings.HasPrefix(line, " "):
			at++
		}
	}
	return out
}

// The mutants of `file` (relative to here) on the lines `at`: none in a
// test file or a generated one.
func mutants(file string, lines map[int]bool) ([]mutant, error) {
	if !strings.HasSuffix(file, ".go") || strings.HasSuffix(file, "_test.go") {
		return nil, nil
	}
	fset := token.NewFileSet()
	f, err := parser.ParseFile(fset, file, nil, parser.ParseComments)
	if err != nil {
		return nil, err
	}
	if ast.IsGenerated(f) {
		return nil, nil
	}
	var out []mutant
	add := func(p token.Pos, old token.Token, new token.Token, in *ast.FuncDecl) {
		at := fset.Position(p)
		if !lines[at.Line] {
			return
		}
		m := mutant{
			File:        file,
			Span:        span{Start: pos{Line: at.Line, Column: at.Column}, End: pos{Line: at.Line}},
			Replacement: new.String(),
			Genre:       "GoMutants",
			offset:      at.Offset,
			old:         old.String(),
		}
		m.Name = fmt.Sprintf("%s:%d:%d: replace %s with %s", file, at.Line, at.Column, old, new)
		if in != nil {
			m.Function.Name = name(in)
			s := span{Start: pos{Line: fset.Position(in.Pos()).Line}, End: pos{Line: fset.Position(in.End()).Line}}
			m.Function.Span = &s
			m.Name += " in " + m.Function.Name
		}
		out = append(out, m)
	}
	var in *ast.FuncDecl
	var visit func(n ast.Node) bool
	visit = func(n ast.Node) bool {
		switch n := n.(type) {
		case *ast.FuncDecl:
			in = n
			ast.Inspect(n.Body, visit)
			in = nil
			return false
		case *ast.BinaryExpr:
			for _, t := range binary[n.Op] {
				add(n.OpPos, n.Op, t, in)
			}
		case *ast.UnaryExpr:
			if n.Op == token.SUB {
				add(n.OpPos, token.SUB, token.ADD, in)
			}
		case *ast.IncDecStmt:
			add(n.TokPos, n.Tok, incDec[n.Tok], in)
		}
		return true
	}
	ast.Inspect(f, visit)
	sort.SliceStable(out, func(i, j int) bool { return out[i].offset < out[j].offset })
	return out, nil
}

// A function's name, a method's with its receiver's type: `T.M`.
func name(f *ast.FuncDecl) string {
	if f.Recv == nil || len(f.Recv.List) == 0 {
		return f.Name.Name
	}
	t := f.Recv.List[0].Type
	for {
		switch x := t.(type) {
		case *ast.StarExpr:
			t = x.X
		case *ast.IndexExpr:
			t = x.X
		case *ast.IndexListExpr:
			t = x.X
		case *ast.ParenExpr:
			t = x.X
		case *ast.Ident:
			return x.Name + "." + f.Name.Name
		default:
			return f.Name.Name
		}
	}
}

// slimfit's plan (`$SLIMFIT_SELECT`): each listed function's tests.
type plan struct {
	Tests []struct {
		Binary  string `json:"binary"`
		Name    string `json:"name"`
		Timeout int    `json:"timeout"`
	} `json:"tests"`
	Functions []struct {
		File  string `json:"file"`
		Start int    `json:"start"`
		End   int    `json:"end"`
		Tests *[]int `json:"tests"`
	} `json:"functions"`
}

// The tests `m` runs, by index into the plan's, and why; nil: every test
// of the suite.
func chosen(p *plan, m mutant) ([]int, string) {
	if p == nil {
		return nil, "no plan: every test runs"
	}
	set, around := map[int]bool{}, 0
	for _, f := range p.Functions {
		if f.File != m.File || m.Span.Start.Line < f.Start || f.End < m.Span.Start.Line {
			continue
		}
		around++
		if f.Tests == nil {
			return nil, "no test profile names its function: every test runs"
		}
		for _, t := range *f.Tests {
			set[t] = true
		}
	}
	if around == 0 {
		return nil, "in no function the plan lists: every test runs"
	}
	out := make([]int, 0, len(set))
	for t := range set {
		out = append(out, t)
	}
	sort.Ints(out)
	return out, fmt.Sprintf("%d of %d tests run its function", len(out), len(p.Tests))
}

// Runs `m` and answers cargo-mutants' summary of it.
func run(m mutant, p *plan, work string, n int) string {
	src, err := os.ReadFile(m.File)
	if err != nil {
		fmt.Fprintf(os.Stderr, "go-mutants: %s: %v\n", m.Name, err)
		return "Unviable"
	}
	text := string(src[:m.offset]) + m.Replacement + string(src[m.offset+len(m.old):])
	mutated := filepath.Join(work, fmt.Sprintf("%d.go", n))
	abs, _ := filepath.Abs(m.File)
	overlay := filepath.Join(work, fmt.Sprintf("%d.json", n))
	replace, _ := json.Marshal(map[string]map[string]string{"Replace": {abs: mutated}})
	if os.WriteFile(mutated, []byte(text), 0o644) != nil || os.WriteFile(overlay, replace, 0o644) != nil {
		return "Unviable"
	}
	pkg := "./" + filepath.Dir(m.File)
	if build := exec.Command("go", "build", "-overlay", overlay, "-o", os.DevNull, pkg); build.Run() != nil {
		fmt.Fprintf(os.Stderr, "go-mutants: %s: does not build\n", m.Name)
		return "Unviable"
	}
	tests, why := chosen(p, m)
	fmt.Fprintf(os.Stderr, "go-mutants: %s: %s\n", m.Name, why)
	for _, r := range runs(p, tests, pkg) {
		args := []string{"test", "-overlay", overlay, "-count=1", "-vet=off", "-failfast"}
		if r.names != nil {
			args = append(args, "-run", "^("+strings.Join(r.names, "|")+")$")
		}
		// `go test` ends itself at its -timeout (10m unless given). `go` is
		// slimfit's shim under `slimfit check`: one run here may be several.
		if r.timeout > 0 {
			args = append(args, "-timeout", fmt.Sprintf("%ds", r.timeout))
		}
		test := exec.Command("go", append(args, r.pkg)...)
		test.Stdout, test.Stderr = os.Stderr, os.Stderr
		if test.Run() != nil {
			return "CaughtMutant"
		}
	}
	return "MissedMutant"
}

// One `go test` of a mutant: a package, the tests of it to run (nil:
// every one), under the sum of their timeouts.
type testRun struct {
	pkg     string
	names   []string
	timeout int
}

// The `go test`s of the plan's `tests`, each test in the package the test
// run named it by, since a test of another package may run the mutated
// function too; nil `tests`: one, of every test of the suite, for the
// same reason.
func runs(p *plan, tests []int, pkg string) []testRun {
	if tests == nil {
		every := testRun{pkg: "./..."}
		if p != nil {
			for _, t := range p.Tests {
				every.timeout += t.Timeout
			}
		}
		return []testRun{every}
	}
	by := map[string]*testRun{}
	for _, t := range tests {
		in := p.Tests[t].Binary
		if in == "" {
			in = pkg
		}
		if by[in] == nil {
			by[in] = &testRun{pkg: in, names: []string{}}
		}
		by[in].names = append(by[in].names, regexp.QuoteMeta(p.Tests[t].Name))
		by[in].timeout += p.Tests[t].Timeout
	}
	out := make([]testRun, 0, len(by))
	for _, r := range by {
		out = append(out, *r)
	}
	sort.Slice(out, func(i, j int) bool { return out[i].pkg < out[j].pkg })
	return out
}

func main() {
	var diff, output string
	var listing bool
	var picks []*regexp.Regexp
	args := os.Args[1:]
	for i := 0; i < len(args); i++ {
		next := func() string {
			i++
			if i == len(args) {
				fail("%s needs a value", args[i-1])
			}
			return args[i]
		}
		switch a := args[i]; a {
		case "--in-diff":
			diff = next()
		case "--output":
			output = next()
		case "-F":
			re, err := regexp.Compile(`^(?:` + next() + `)$`)
			if err != nil {
				fail("-F: %v", err)
			}
			picks = append(picks, re)
		case "--list":
			listing = true
		case "--json":
		default:
			fail("no such argument %q", a)
		}
	}
	if diff == "" || output == "" {
		fail("--output <file> and --in-diff <diff> are needed: nothing mutates the whole codebase")
	}
	text, err := os.ReadFile(diff)
	if err != nil {
		fail("%v", err)
	}
	lines := added(string(text))
	files := make([]string, 0, len(lines))
	for f := range lines {
		files = append(files, f)
	}
	sort.Strings(files)
	kept := []mutant{}
	for _, f := range files {
		ms, err := mutants(f, lines[f])
		if err != nil {
			fail("%v", err)
		}
		for _, m := range ms {
			if listing || picked(picks, m.Name) {
				kept = append(kept, m)
			}
		}
	}
	if listing {
		out := bufio.NewWriter(os.Stdout)
		enc := json.NewEncoder(out)
		enc.SetIndent("", " ")
		enc.SetEscapeHTML(false)
		if enc.Encode(kept) != nil || out.Flush() != nil {
			os.Exit(1)
		}
		return
	}
	os.Remove(output)
	if len(kept) == 0 {
		return
	}
	var p *plan
	if path := os.Getenv("SLIMFIT_SELECT"); path != "" {
		if text, err := os.ReadFile(path); err == nil {
			p = &plan{}
			if json.Unmarshal(text, p) != nil {
				p = nil
			}
		}
	}
	work := filepath.Join(filepath.Dir(output), "go-mutants-overlay")
	os.RemoveAll(work)
	if err := os.MkdirAll(work, 0o755); err != nil {
		fail("%v", err)
	}
	type outcome struct {
		Scenario struct {
			Mutant mutant `json:"Mutant"`
		} `json:"scenario"`
		Summary string `json:"summary"`
	}
	outcomes := make([]outcome, len(kept))
	for i, m := range kept {
		outcomes[i].Scenario.Mutant = m
		outcomes[i].Summary = run(m, p, work, i)
	}
	os.RemoveAll(work)
	file, err := os.Create(output)
	if err != nil {
		fail("%v", err)
	}
	enc := json.NewEncoder(file)
	enc.SetIndent("", " ")
	enc.SetEscapeHTML(false)
	if err := enc.Encode(map[string]any{"outcomes": outcomes}); err != nil || file.Close() != nil {
		fail("%v", err)
	}
}

func picked(picks []*regexp.Regexp, name string) bool {
	for _, re := range picks {
		if re.MatchString(name) {
			return true
		}
	}
	return false
}

func fail(format string, args ...any) {
	fmt.Fprintf(os.Stderr, "go-mutants: "+format+"\n", args...)
	os.Exit(2)
}
