" Elixir.
if exists('b:current_syntax')
  finish
endif
syntax keyword elixirKeyword do end fn case cond if unless else receive after try rescue catch raise throw reraise with for when and or not in quote unquote super
syntax keyword elixirInclude import require alias use
syntax keyword elixirDefine def defp defmodule defmacro defmacrop defstruct defprotocol defimpl defdelegate defguard defguardp defexception defoverridable nextgroup=elixirName skipwhite
syntax match elixirName contained +[a-z_]\w*[?!]\?+
syntax match elixirModule +\<[A-Z]\w*\(\.[A-Z]\w*\)*+
syntax keyword elixirBool true false nil
syntax match elixirAtom +:\@<!:[A-Za-z_]\w*[?!]\?+
syntax match elixirAtom +\<[a-z_]\w*[?!]\?:\ze\s+
syntax match elixirAttr +@[a-z_]\w*+
syntax match elixirNumber +\<\(0x\x\+\|0b[01]\+\|\d[0-9_]*\(\.\d\+\)\?\)\>+
syntax match elixirOperator +|>\|<>\|->\|<-\|=>\|\\\\+
syntax region elixirString start=+"+ skip=+\\.+ end=+"+ contains=elixirInside
syntax region elixirString start=+"""+ end=+"""+ contains=elixirInside
syntax region elixirString start=+\~[a-zA-Z]\z([/|"']\)+ skip=+\\.+ end=+\z1+
syntax region elixirInside contained matchgroup=Special start=+#{+ end=+}+ contains=TOP
syntax match elixirComment +#{\@!.*$+
highlight default link elixirKeyword Statement
highlight default link elixirInclude Include
highlight default link elixirDefine Define
highlight default link elixirName Function
highlight default link elixirModule Type
highlight default link elixirBool Boolean
highlight default link elixirAtom Constant
highlight default link elixirAttr PreProc
highlight default link elixirNumber Number
highlight default link elixirOperator Operator
highlight default link elixirString String
highlight default link elixirComment Comment
let b:current_syntax = 'elixir'
