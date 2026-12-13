; art.LSP   area-text    BRIAN DAVIS

;; Create TXT25 style with height 0.0 once when file loads (if not already present)
(if (not (tblsearch "STYLE" "TXT25"))
  (command "STYLE" "TXT25" "Arial" 0.0 "" "" "" "" "")
)

(defun my-rtos (num mode prec / sign int-part frac-part mult str-frac)
  (if (not (numberp num))
    "0.00"
    (progn
      (if (not (numberp prec)) (setq prec 2))
      (if (< num 0.0)
        (progn (setq sign "-") (setq num (abs num)))
        (setq sign "")
      )
      (setq mult (expt 10.0 prec))
      (setq num (/ (fix (+ (* num mult) 0.5)) mult))
      (setq int-part (fix num))
      (if (<= prec 0)
        (strcat sign (itoa int-part))
        (progn
          (setq frac-part (fix (+ (* (- num int-part) mult) 0.5)))
          (setq str-frac (itoa frac-part))
          (while (< (strlen str-frac) prec)
            (setq str-frac (strcat "0" str-frac))
          )
          (strcat sign (itoa int-part) "." str-frac)
        )
      )
    )
  )
)

;; Parse CANNOSCALE string (e.g. "1:100" -> 100.0) with CANNOSCALEVALUE & DIMSCALE fallbacks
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

;; Calculate (area perimeter) directly from LWPOLYLINE vertices
(defun calc-poly-props (ent / edata pts closed i n p1 p2 area perim)
  (setq edata (entget ent))
  (setq pts nil)
  (setq closed (= (logand (cdr (assoc 70 edata)) 1) 1))

  (foreach item edata
    (if (= (car item) 10)
      (setq pts (append pts (list (cdr item))))
    )
  )

  (setq area 0.0)
  (setq perim 0.0)
  (setq n (length pts))
  (setq i 0)

  (while (< i (1- n))
    (setq p1 (nth i pts))
    (setq p2 (nth (1+ i) pts))
    (setq perim (+ perim (distance p1 p2)))
    (setq area (+ area (- (* (car p1) (cadr p2)) (* (car p2) (cadr p1)))))
    (setq i (1+ i))
  )

  (if (> n 2)
    (progn
      (setq p1 (nth (1- n) pts))
      (setq p2 (nth 0 pts))
      (if closed
        (setq perim (+ perim (distance p1 p2)))
      )
      (setq area (+ area (- (* (car p1) (cadr p2)) (* (car p2) (cadr p1)))))
    )
  )

  (list (abs (/ area 2.0)) perim)
)

;; Program to label area in sq.m
(defun C:art (/ ea props ap sc cx)
  (setq ea (entsel "\nPlease choose POLYLINE: "))
  (if ea
    (progn
      (setq props (calc-poly-props (car ea)))
      (setq ap (car props))
      (setq sc (get-anno-factor))
      (setq cx (getpoint "\nEnter point to Place AREA : "))
      (setvar "TEXTSTYLE" "TXT25")
      (setq ap (strcat (my-rtos ap 2 2) " sq.m"))
      (command "layer" "m" "AREA-VALUES" "c" "7" "" "")
      (command "text" cx (* 2.5 sc) "" ap)
    )
  )
  (princ)
)

;; Program to label area in hectares
(defun C:arth (/ ea props ap sc cx aph)
  (setq ea (entsel "\nPlease choose POLYLINE: "))
  (if ea
    (progn
      (setq props (calc-poly-props (car ea)))
      (setq ap (/ (car props) 10000.0))
      (setq sc (get-anno-factor))
      (setq cx (getpoint "\nEnter point to Place AREA : "))
      (setvar "TEXTSTYLE" "TXT25")
      (setq aph (strcat (my-rtos ap 2 2) " ha"))
      (command "layer" "m" "AREA-VALUES" "c" "7" "" "")
      (command "text" cx (* 2.5 sc) "" aph)
    )
  )
  (princ)
)

;; Program to label perimeter/length in m
(defun C:PLL (/ ea props perim sc cx lbl)
  (setq ea (entsel "\nPlease choose POLYLINE: "))
  (if ea
    (progn
      (setq props (calc-poly-props (car ea)))
      (setq perim (cadr props))
      (setq sc (get-anno-factor))
      (setq cx (getpoint "\nEnter point to Place LENGTH : "))
      (setvar "TEXTSTYLE" "TXT25")
      (setq lbl (strcat (my-rtos perim 2 3) " m"))
      (command "layer" "m" "LENGTH-VALUES" "c" "7" "" "")
      (command "text" cx (* 2.5 sc) "" lbl)
    )
  )
  (princ)
)
