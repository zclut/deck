" WGSL shaders.
if exists('b:current_syntax')
  finish
endif
syntax keyword wgslKeyword alias break case const const_assert continue continuing default diagnostic discard else enable fn for if let loop override requires return struct switch var while
syntax keyword wgslType bool f16 f32 i32 u32 array atomic ptr sampler sampler_comparison
syntax match wgslType +\<\(vec[234][fihu]\?\|mat[234]x[234][fh]\?\|texture_\w\+\)\>+
syntax keyword wgslBool true false
syntax match wgslAttr +@\w\++
syntax match wgslFunction +\<\w\+\ze\s*(+
syntax match wgslNumber +\<\(0x\x\+\|\d\+\(\.\d*\)\?\(e[+-]\?\d\+\)\?\)[fhiu]\?\>+
syntax match wgslComment +//.*$+
syntax region wgslComment start=+/\*+ end=+\*/+
highlight default link wgslKeyword Statement
highlight default link wgslType Type
highlight default link wgslBool Boolean
highlight default link wgslAttr PreProc
highlight default link wgslFunction Function
highlight default link wgslNumber Number
highlight default link wgslComment Comment
let b:current_syntax = 'wgsl'
