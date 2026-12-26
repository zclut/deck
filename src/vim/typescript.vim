" Loaded after vim's own TypeScript. Two of its rules for arrow functions
" take exponential time on common lines like `a.reduce((sum, x) => …)`, and
" vim then switches the colors off ('redrawtime' exceeded). These are the
" same rules without the repetition inside a repetition.
if !hlexists('typescriptArrowFuncDef')
  finish
endif
let s:cpo = &cpo
set cpo&vim
syntax clear typescriptArrowFuncDef
syntax match   typescriptArrowFuncDef          contained /\K\k*\s*=>/
  \ contains=typescriptArrowFuncArg,typescriptArrowFunc
  \ nextgroup=@typescriptExpression,typescriptBlock
  \ skipwhite skipempty
syntax match   typescriptArrowFuncDef          contained /(\%(\_[^()]\|(\_[^()]*)\)*)\_s*=>/
  \ contains=typescriptArrowFuncArg,typescriptArrowFunc,@typescriptCallSignature
  \ nextgroup=@typescriptExpression,typescriptBlock
  \ skipwhite skipempty
syntax region  typescriptArrowFuncDef          contained start=/(\%(\_[^()]\|(\_[^()]*)\)*):/ matchgroup=typescriptArrowFunc end=/=>/
  \ contains=typescriptArrowFuncArg,typescriptTypeAnnotation,@typescriptCallSignature
  \ nextgroup=@typescriptExpression,typescriptBlock
  \ skipwhite skipempty keepend
let &cpo = s:cpo
unlet s:cpo
