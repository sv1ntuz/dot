/* Position-independent image: linked at 0, start.S applies R_AARCH64_RELATIVE itself. */
ENTRY(_head)

SECTIONS
{
	. = 0;
	.text : {
		KEEP(*(.text.head))
		*(.text .text.*)
	}
	. = ALIGN(16);
	.rodata : { *(.rodata .rodata.*) }
	. = ALIGN(8);
	.rela.dyn : {
		__rela_start = .;
		*(.rela .rela.*)
		__rela_end = .;
	}
	.dynamic : { *(.dynamic) }
	.dynsym : { *(.dynsym) }
	.dynstr : { *(.dynstr) }
	.hash : { *(.hash) }
	.gnu.hash : { *(.gnu.hash) }
	. = ALIGN(4096);
	.data : { *(.data .data.*) *(.got .got.*) }
	. = ALIGN(4096);
	__file_end = .;

	.bss (NOLOAD) : {
		__bss_start = .;
		*(.bss .bss.*) *(COMMON)
		. = ALIGN(4096);
		__bss_end = .;
	}
	. = ALIGN(16);
	. += 0x40000;            /* 256 KiB boot stack */
	__stack_top = .;
	/* 64 MiB: whole-screen buffers and room to grow across hot reloads
	   (tools/reload.sh refuses an image bigger than what ABL reserved) */
	. = ALIGN(0x4000000);
	_end = .;

	/DISCARD/ : { *(.comment) *(.note .note.*) *(.eh_frame*) *(.interp) }
}
