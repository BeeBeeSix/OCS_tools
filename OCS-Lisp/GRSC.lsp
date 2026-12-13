; GRSC.lsp - Graphic Scale Bar for OpenCADStudio (Model Space in Meters / Paper in mm)
; Creates a 50 mm paper-equivalent alternating scale bar (5 divisions) on layer "ANNO-SCALE"

(if (not (tblsearch "STYLE" "TXT25"))
  (command "STYLE" "TXT25" "Arial" 0.0 "" "" "" "" "")
)

;; Format number cleanly (removes trailing .00 for whole numbers, keeps decimals like 2.5 or 12.5)
(defun fmt-scale-num (num / int-val tenths)
  (setq int-val (fix (+ num 0.0001)))
  (if (< (abs (- num int-val)) 0.001)
    (itoa int-val)
    (progn
      (setq tenths (fix (+ (* (- num int-val) 10.0) 0.5)))
      (if (= tenths 10)
        (itoa (1+ int-val))
        (strcat (itoa int-val) "." (itoa tenths))
      )
    )
  )
)

;; Parse annotation scale multiplier (e.g., 1:1 -> 1.0, 1:0.5 -> 0.5, 1:2 -> 2.0)
(defun get-anno-factor (/ csv cs pos num den ds)
  (setq csv (getvar "CANNOSCALEVALUE"))
  (if (and (numberp csv) (> csv 0.0))
    (/ 1.0 csv)
    (progn
      (setq cs (getvar "CANNOSCALE"))
      (if (and (= (type cs) 'STR) (setq pos (vl-string-search ":" cs)))
        (progn
          (setq num (atof (substr cs 1 pos)))
          (setq den (atof (substr cs (+ pos 2))))
          (if (and (> num 0.0) (> den 0.0))
            (/ den num)
            1.0
          )
        )
        (progn
          (setq ds (getvar "DIMSCALE"))
          (if (and (numberp ds) (> ds 0.0)) ds 1.0)
        )
      )
    )
  )
)

(defun C:grsc (/ sc true-scale bar-len bar-h txt-h x0 y0 x1 x2 x3 x4 x5 x-mid y-top y-mid y-lbl y-title pt
                 step-val i xi lbl-str title-lbl old-lay)
  (setq sc (get-anno-factor))

  ;; Model space is in meters, paper is in mm:
  ;; 50 mm on paper = 50 * sc meters in model space (e.g., sc=1.0 -> 50m at 1:1000)
  (setq true-scale (* sc 1000.0))
  (setq bar-len (* 50.0 sc))
  (setq bar-h (* 1.6 sc))
  (setq txt-h (* 2.5 sc))

  (setq pt (getpoint "\nPick bottom-left insertion point for Scale Bar: "))
  (if pt
    (progn
      (setq old-lay (getvar "CLAYER"))
      (command "layer" "m" "ANNO-SCALE" "c" "7" "" "")
      (setvar "TEXTSTYLE" "TXT25")

      ;; Bar X and Y coordinates (divided into 5 equal segments: 0.2, 0.4, 0.6, 0.8, 1.0)
      (setq x0 (car pt))
      (setq x1 (+ x0 (* bar-len 0.20)))
      (setq x2 (+ x0 (* bar-len 0.40)))
      (setq x3 (+ x0 (* bar-len 0.60)))
      (setq x4 (+ x0 (* bar-len 0.80)))
      (setq x5 (+ x0 bar-len))
      (setq x-mid (+ x0 (* bar-len 0.50)))

      (setq y0 (cadr pt))
      (setq y-top (+ y0 bar-h))
      (setq y-mid (+ y0 (/ bar-h 2.0)))
      (setq y-lbl (+ y-top (* txt-h 0.45)))
      (setq y-title (+ y-lbl (* txt-h 1.65)))

      ;; Outer border box, center horizontal divider, & 4 vertical division lines
      (command "line" (list x0 y0) (list x5 y0) (list x5 y-top) (list x0 y-top) "c")
      (command "line" (list x0 y-mid) (list x5 y-mid) "")
      (command "line" (list x1 y0) (list x1 y-top) "")
      (command "line" (list x2 y0) (list x2 y-top) "")
      (command "line" (list x3 y0) (list x3 y-top) "")
      (command "line" (list x4 y0) (list x4 y-top) "")

      ;; Alternating solid fills (checkerboard style across all 5 segments)
      ;; Note: SOLID requires corners in bowtie order (BL, BR, TL, TR)
      (command "solid" (list x0 y-mid) (list x1 y-mid) (list x0 y-top) (list x1 y-top) "")
      (command "solid" (list x1 y0)    (list x2 y0)    (list x1 y-mid) (list x2 y-mid) "")
      (command "solid" (list x2 y-mid) (list x3 y-mid) (list x2 y-top) (list x3 y-top) "")
      (command "solid" (list x3 y0)    (list x4 y0)    (list x3 y-mid) (list x4 y-mid) "")
      (command "solid" (list x4 y-mid) (list x5 y-mid) (list x4 y-top) (list x5 y-top) "")

      ;; All 6 division tick labels (0, 10, 20, 30, 40, 50m at 1:1000)
      (setq step-val (/ bar-len 5.0))
      (setq i 0)
      (while (<= i 5)
        (setq xi (+ x0 (* i step-val)))
        (setq lbl-str (fmt-scale-num (* i step-val)))
        (if (= i 5)
          (setq lbl-str (strcat lbl-str "m"))
        )
        (command "text" "j" "c" (list xi y-lbl) txt-h "" lbl-str)
        (setq i (1+ i))
      )

      ;; Centered title label above tick numbers
      (setq title-lbl (strcat "SCALE 1 : " (fmt-scale-num true-scale)))
      (command "text" "j" "c" (list x-mid y-title) txt-h "" title-lbl)

      (if old-lay (setvar "CLAYER" old-lay))
    )
  )
  (princ)
)
