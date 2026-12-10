* Hello World
        TYP     BIN
        DSK     hello.bin
        ORG     $0800

TEXT_PAGE1 EQU $0400

        LDX #10
PRINT   LDA HELLO,X
        STA TEXT_PAGE1,X
        DEX
        BPL PRINT

LOOP    JMP LOOP

HELLO ASC "HELLO WORLD"