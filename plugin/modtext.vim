" %Text (ModText) for Vim and Neovim.
"
" This file is what makes the repository itself a plugin, so that a plugin manager given
" `modtext/modtext` needs nothing more.  The support itself is in editors/vim, which this puts
" on the runtime path.

if exists('g:loaded_modtext')
  finish
endif
let g:loaded_modtext = 1

let s:support = expand('<sfile>:p:h:h') . '/editors/vim'
if index(split(&runtimepath, ','), s:support) < 0
  execute 'set runtimepath+=' . fnameescape(s:support)
endif
unlet s:support

" Filetype detection is set here and not left to editors/vim/ftdetect, which is read only if
" it was on the runtime path before detection was switched on.
augroup filetypedetect
  autocmd BufNewFile,BufRead *.mt setfiletype modtext
augroup END
