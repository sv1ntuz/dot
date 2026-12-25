/* One image for all user processes. Code and assets are shared and read-only; data,
   bss and stack are private (src/proto.rs: UBASE, UDATA). */
ENTRY(_start)
SECTIONS
{
	. = 0x4000000000;
	.text : { KEEP(*(.text.start)) *(.text .text.*) }
	.rodata : ALIGN(64) { *(.rodata .rodata.*) *(.data.rel.ro .data.rel.ro.*) *(.got .got.*) }
	. = 0x4001000000;
	.data : { *(.data .data.*) }
	.bss (NOLOAD) : ALIGN(64) { *(.bss .bss.*) *(COMMON) }
	_end = .;
	/DISCARD/ : { *(.comment) *(.note .note.*) *(.eh_frame*) *(.interp) }
}
