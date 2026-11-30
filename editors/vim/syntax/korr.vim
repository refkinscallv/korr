" Vim syntax file for Korr (.krr)
if exists("b:current_syntax") | finish | endif

syn keyword korrKeyword let const fn return if else while for in break continue match struct impl enum try catch finally throw import as and or not
syn keyword korrConstant true false null
syn keyword korrSelf self
syn keyword korrType int float str bool array map any error range
syn keyword korrBuiltin print input len type assert assert_eq clock
syn keyword korrModule math json fs os time encoding crypto html http db log re path csv
syn match korrNumber "\<\d[0-9_]*\(\.\d[0-9_]*\)\?\([eE][+-]\?\d\+\)\?\>"
syn match korrNumber "\<0x[0-9a-fA-F_]\+\>"
syn match korrFunction "\<fn\s\+\zs[A-Za-z_]\w*"
syn match korrStruct "\<\(struct\|impl\|enum\)\s\+\zs[A-Za-z_]\w*"
syn match korrOperator "|>\|??\|?\.\|\.\.=\|\.\.\|=>\|[-+*/%=<>!]=\?"
syn region korrInterp matchgroup=korrInterpDelim start="{" end="}" contained contains=TOP
syn region korrString start=+\(html\)\?"+ skip=+\\\\\|\\"+ end=+"+ contains=korrEscape,korrInterp
syn region korrRawString start=+'+ end=+'+
syn match korrEscape "\\[nrt0\\\"{}]" contained
syn match korrComment "//.*$" contains=korrTodo
syn region korrComment start="/\*" end="\*/" contains=korrTodo
syn keyword korrTodo TODO FIXME NOTE contained

hi def link korrKeyword Keyword
hi def link korrConstant Constant
hi def link korrSelf Special
hi def link korrType Type
hi def link korrBuiltin Function
hi def link korrModule Include
hi def link korrNumber Number
hi def link korrFunction Function
hi def link korrStruct Structure
hi def link korrOperator Operator
hi def link korrString String
hi def link korrRawString String
hi def link korrEscape SpecialChar
hi def link korrInterpDelim Delimiter
hi def link korrComment Comment
hi def link korrTodo Todo

let b:current_syntax = "korr"
