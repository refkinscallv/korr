" Indent one level after a block header (fn, if, for, while, match, struct, ...).
if exists("b:did_indent") | finish | endif
let b:did_indent = 1
setlocal indentexpr=KorrIndent(v:lnum) indentkeys=o,O
function! KorrIndent(lnum) abort
    let prev = prevnonblank(a:lnum - 1)
    if prev == 0 | return 0 | endif
    let line = getline(prev)
    let ind = indent(prev)
    if line =~# '^\s*\(fn\|if\|else\|for\|while\|match\|struct\|impl\|try\|catch\|finally\)\>' && line !~# '=>'
        return ind + shiftwidth()
    endif
    if line =~# '\<fn\s*([^)]*)\s*$' || line =~# '[\[{(]\s*$'
        return ind + shiftwidth()
    endif
    return ind
endfunction
