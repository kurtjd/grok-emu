* John Conway's Game of Life
         TYP      BIN
         DSK      life.bin
         ORG      $C00

* Clear pages on init.
         ClrPg    1
         ClrPg    2
* Draw coordinates
]ROW     =        0
         RCoord   10;1;0
         RCoord   12;11;?
]COL     =        0
         CCord    10;1;0
         CCord    28;11;?
* Draw a glider on init.
         ChrSetAt 1;#19;#7;#ALIVE
         ChrSetAt 1;#20;#8;#ALIVE
         ChrSetAt 1;#18;#9;#ALIVE
         ChrSetAt 1;#19;#9;#ALIVE
         ChrSetAt 1;#20;#9;#ALIVE
* Print intro message on init.
         StrSetAt 1;#7;#5;"JOHN CONWAY'S GAME OF LIFE"
         StrSetAt 1;#9;#11;"[SPACE]: PAUSE/RESUME"
         StrSetAt 1;#9;#13;"WHILE PAUSED:"
         StrSetAt 1;#9;#14;"1ST KEY TOGGLE COL"
         StrSetAt 1;#9;#15;"2ND KEY TOGGLE ROW"
         StrSetAt 1;#9;#18;"[PRESS ANY KEY TO PLAY]"
         WaitKey

* Begin game main loop.
ONPG1    NextGen  1;2
ONPG2    NextGen  2;1

* Simulate next generation.
* Offset LROWS and LCOLS because we count down and stop at 1.
NextGen  MAC
         LDX      #LROWS+2
* Simulate next row of cells.
RSTR     LDY      #LCOLS+1
         SetRow   ]1;AROW;{0-2}
         SetRow   ]1;CROW;0
         SetRow   ]2;DROW;0
         SetRow   ]1;BROW;2
* Simulate current cell.
CSTR     LDA      #0
         STA      CNT
* Count number of living neighbors.
* Column to the left.
         DEY
         Nghbr    AROW
         Nghbr    CROW
         Nghbr    BROW
* Current column.
         INY
         Nghbr    AROW
         Nghbr    BROW
* Column to the right.
         INY
         Nghbr    AROW
         Nghbr    CROW
         Nghbr    BROW
         DEY
* Determine next state.
         LDA      CNT
* Always come alive with 3 neighbors.
         CMP      #3
         BEQ      LIVE
* Always die if neither 2 or 3 neighbors.
         CMP      #2
         BNE      DIE
* Otherwise, remain the same.
         ChrGet   CROW
         JMP      CEND
* Load correct character for cell's next state.
LIVE     LDA      #ALIVE
         JMP      CEND
DIE      LDA      #DEAD
* Complete updating current cell.
CEND     ChrSet
         DEY
         BEQ      REND
         JMP      CSTR
* Complete updating row of cells.
REND     DEX
         DEX
         BEQ      GEND
         JMP      RSTR
* Complete updating generation of cells.
* And handle key press.
GEND     BIT      PG]2_SW
         LDA      KYRD
         CMP      #$80
         BCC      PGJMP
         Keyh     ]2
PGJMP    JMP      ONPG]2
         EOM

* Key handling.
Keyh     MAC
         BIT      KYST
* First key must be space to pause,
* otherwise just continue with main loop.
         CMP      #" "
         BNE      END
         JSR      BEEP
* Wait for column coodrinate.
GCS      WaitKey
* Is the second key pressed a digit column?
GCN      CMP      #"0"
         BCC      KYE
         CMP      #"9"+1
         BCS      GCA
         SBC      #"0"-2
         TAY
         JMP      GRS
* Or is it a letter column?
GCA      CMP      #"?"
         BCC      KYE
         CMP      #"Z"+1
         BCS      KYE
         SBC      #"?"-2-10
         TAY
* Wait for row coodrinate.
GRS      WaitKey
* Is the third key pressed a digit row?
GRN      CMP      #"0"
         BCC      KYE
         CMP      #"9"+1
         BCS      GRA
         SBC      #"0"-2
         ASL      A
         TAX
         JMP      UPDATE
* Or is it a letter row?
GRA      CMP      #"?"
         BCC      KYE
         CMP      #"J"+1
         BCS      KYE
         SBC      #"?"-2-10
         ASL      A
         TAX
* If we got valid col/row coordinate keys,
* toggle the state of that cell then ask again
* for coordinates.
UPDATE   SetRow   ]1;DROW;0
         ChrGet   DROW
         CMP      #ALIVE
         BNE      KDD
         ChrSet   #DEAD
         JMP      GCS
KDD      ChrSet   #ALIVE
         JMP      GCS
* User is done entering coordinates.
KYE      JSR      BEEP
END      EOM

* Wait for a key press.
WaitKey  MAC
LOOP     LDA      KYRD
         CMP      #$80
         BCC      LOOP
         BIT      KYST
         EOM

* Compare neighbor.
Nghbr    MAC
* If the neighbor is alive, increment our counter.
         ChrGet   ]1
         CMP      #ALIVE
         BNE      END
         INC      CNT
END      EOM

* Clear page.
* This could be more efficient since I don't need
* to arbitrarily index, but only called at startup
* so just going with this.
ClrPg    MAC
         LDX      #SROWS
RSTR     LDY      #SCOLS
         SetRow   ]1;DROW;0
CSTR     ChrSet   #DEAD
         DEY
         BPL      CSTR
         DEX
         DEX
         BPL      RSTR
         EOM

* Draw row coordinate.
RCoord   MAC
]ROW     =        0
         LUP      ]1
* Leftmost column.
         ChrSetAt 1;#0;{#]2+#]ROW};{#"]3"+#]ROW}
         ChrSetAt 2;#0;{#]2+#]ROW};{#"]3"+#]ROW}
* Rightmost column.
         ChrSetAt 1;#SCOLS;{#]2+#]ROW};{#"]3"+#]ROW}
         ChrSetAt 2;#SCOLS;{#]2+#]ROW};{#"]3"+#]ROW}
]ROW     =        ]ROW+1
         --^
         EOM

* Draw column coordinate.
CCord    MAC
]COL     =        0
         LUP      ]1
* Top row.
         ChrSetAt 1;{#]2+#]COL};#0;{#"]3"+#]COL}
         ChrSetAt 2;{#]2+#]COL};#0;{#"]3"+#]COL}
* Bottom row.
         ChrSetAt 1;{#]2+#]COL};#23;{#"]3"+#]COL}
         ChrSetAt 2;{#]2+#]COL};#23;{#"]3"+#]COL}
]COL     =        ]COL+1
         --^
         EOM

* Update row the page pointer points to.
SetRow   MAC
         LDA      PG]1_ROW+]3,X
         STA      ]2
         LDA      PG]1_ROW+]3+1,X
         STA      ]2+1
         EOM

* Get character from column of current row and page.
ChrGet   MAC
         LDA      (]1),Y
         EOM

* Set character at column of current row and page.
ChrSet   MAC
         DO       ]0
         LDA      ]1
         FIN
         STA      (DROW),Y
         EOM

* Set character at Y and X.
ChrSetAt MAC
         LDX      ]3*2
         LDY      ]2
         SetRow   ]1;DROW;0
         ChrSet   ]4
         EOM

* Set string at Y and X.
StrSetAt MAC
         JMP      START
* Place string in memory with leading length byte.
MSG      STR      ]4
* Set the row and initalize X/Y.
START    LDX      ]3*2
         SetRow   ]1;DROW;0
         LDX      #0
         LDY      ]2
* Copy bytes from string to row.
LOOP     LDA      MSG+1,X
         ChrSet
         INY
         INX
         CPX      MSG
         BNE      LOOP
         EOM

KYRD     EQU      $C000
KYST     EQU      $C010
BEEP     EQU      $FBDD

DEAD     EQU      " "
ALIVE    EQU      "#"

* Holds the count of living neighbors for current cell.
CNT      EQU      $0A

* Two bytes per row.
SROWS    EQU      24*2-2
LROWS    EQU      22*2-2

SCOLS    EQU      39
LCOLS    EQU      37

* Above, current, below, and destination row pointers.
AROW     EQU      $00
CROW     EQU      $02
BROW     EQU      $04
DROW     EQU      $06

* Keeping a lookup table for indexing video memory rows
* appears to be more efficient than using the formula.
*
* But... still way less efficient than if the video memory
* was linear ugh.
PG1_SW   EQU      $C054
PG1_ROW  DA       $400
         DA       $480
         DA       $500
         DA       $580
         DA       $600
         DA       $680
         DA       $700
         DA       $780
         DA       $428
         DA       $4A8
         DA       $528
         DA       $5A8
         DA       $628
         DA       $6A8
         DA       $728
         DA       $7A8
         DA       $450
         DA       $4D0
         DA       $550
         DA       $5D0
         DA       $650
         DA       $6D0
         DA       $750
         DA       $7D0

PG2_SW   EQU      $C055
PG2_ROW  DA       $800
         DA       $880
         DA       $900
         DA       $980
         DA       $A00
         DA       $A80
         DA       $B00
         DA       $B80
         DA       $828
         DA       $8A8
         DA       $928
         DA       $9A8
         DA       $A28
         DA       $AA8
         DA       $B28
         DA       $BA8
         DA       $850
         DA       $8D0
         DA       $950
         DA       $9D0
         DA       $A50
         DA       $AD0
         DA       $B50
         DA       $BD0
