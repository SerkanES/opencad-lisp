;;; ===========================================================================
;;; PICKAREA.LSP  -  Area by clicking inside a closed region
;;; Requires the OpenCAD LISP plugin 1.1 or later (oc-highlight).
;;; ---------------------------------------------------------------------------
;;; Click inside any closed area - lines, arcs, circles, ellipses, polylines
;;; (with arc segments), rectangles, splines, or any mix of them that meet or
;;; cross. The boundary that is measured is highlighted, and its area and
;;; perimeter are shown on the command line. Islands are subtracted.
;;;
;;; Commands
;;;   PICKAREA  1. Pick an interior point: the boundary is highlighted and the
;;;                area and perimeter are shown.
;;;             2. Pick where the area label goes - or press Enter (right-click)
;;;                to skip the label. Esc ends the command.
;;;             3. Pick the next interior point, ... Enter ends the command.
;;;   PASET     Settings: units, decimals, label on/off, label height,
;;;             perimeter in the label, draw boundary polylines.
;;;
;;; Notes
;;;   * Objects on frozen or switched-off layers are not used as boundaries.
;;;   * Ends must really meet (no gap tolerance), as for a hatch with gap 0.
;;;   * Turn object snap off (F3) if a click near a line snaps onto it.
;;; ===========================================================================

(if (not *pa-scale*)    (setq *pa-scale*    1.0))   ; area multiplier, e.g. 0.000001 for mm2 -> m2
(if (not *pa-dec*)      (setq *pa-dec*      2))     ; decimal places
(if (not *pa-suffix*)   (setq *pa-suffix*   ""))    ; area unit text, e.g. " m2"
(if (not *pa-lsuffix*)  (setq *pa-lsuffix*  ""))    ; length unit text, e.g. " m"
(if (not *pa-label*)    (setq *pa-label*    "Yes")) ; "Yes" = ask for a label position
(if (not *pa-labper*)   (setq *pa-labper*   "No"))  ; "Yes" = perimeter on a second label line
(if (not *pa-txth*)     (setq *pa-txth*     2.5))   ; label text height
(if (not *pa-keep*)     (setq *pa-keep*     "No"))  ; "Yes" = draw the boundary polylines

;; area in the chosen units; lengths use the matching length factor
(defun pa:area (a) (rtos (* a *pa-scale*) 2 *pa-dec*))
(defun pa:len (l) (rtos (* l (sqrt (abs *pa-scale*))) 2 *pa-dec*))

(defun c:PICKAREA ()
  (if oc-highlight
    (pa:run)
    (alert "PICKAREA needs the OpenCAD LISP plugin 1.1 or later."))
  (princ))

(defun pa:label (pos a p / txt)
  (setq txt (strcat "Area: " (pa:area a) *pa-suffix*))
  (if (= *pa-labper* "Yes")
    (setq txt (strcat txt "\\PPerimeter: " (pa:len p) *pa-lsuffix*)))
  (entmake (list '(0 . "MTEXT") (cons 10 pos) (cons 40 *pa-txth*)
                 '(71 . 5) (cons 1 txt))))

(defun pa:run (/ pt res lp)
  (princ "\nPICKAREA - Enter to finish.")
  (while (setq pt (getpoint "\nPick interior point <Enter to finish>: "))
    ;; highlight the boundary that is measured
    (if (setq res (oc-highlight pt))
      (progn
        (princ (strcat "\n  Area: " (pa:area (car res)) *pa-suffix*
                       "   Perimeter: " (pa:len (cadr res)) *pa-lsuffix*))
        (if (= *pa-keep* "Yes") (bpoly pt))
        (if (= *pa-label* "Yes")
          (progn
            (if (setq lp (getpoint "\nPick label position <Enter = no label>: "))
              (pa:label lp (car res) (cadr res)))
            (oc-highlight nil))))
      (princ "\n  No closed area found around that point.")))
  (redraw)
  (princ))

(defun pa:yesno (msg cur / k)
  (initget "Yes No")
  (setq k (getkword (strcat msg " [Yes/No] <" cur ">: ")))
  (if k k cur))

(defun pa:suffix (msg cur / v)
  (setq v (getstring T (strcat msg ", . for none <" cur ">: ")))
  (cond ((= v ".") "")
        ((and v (/= v "")) (strcat " " v))
        (T cur)))

(defun c:PASET (/ v)
  (setq v (getreal (strcat "\nArea multiplier (1 = drawing units, 0.000001 = mm2 to m2) <"
                           (rtos *pa-scale* 2 8) ">: ")))
  (if v (setq *pa-scale* v))
  (setq v (getint (strcat "\nDecimal places <" (itoa *pa-dec*) ">: ")))
  (if v (setq *pa-dec* v))
  (setq *pa-suffix* (pa:suffix "\nArea unit text" *pa-suffix*))
  (setq *pa-lsuffix* (pa:suffix "\nLength unit text" *pa-lsuffix*))
  (setq *pa-label* (pa:yesno "\nAsk for an area label after each pick?" *pa-label*))
  (if (= *pa-label* "Yes")
    (progn
      (setq v (getreal (strcat "\nLabel text height <" (rtos *pa-txth* 2 2) ">: ")))
      (if v (setq *pa-txth* v))
      (setq *pa-labper* (pa:yesno "\nPut the perimeter in the label too?" *pa-labper*))))
  (setq *pa-keep* (pa:yesno "\nDraw boundary polylines?" *pa-keep*))
  (princ "\nPICKAREA settings saved for this session.")
  (princ))

(princ "\nPICKAREA loaded. Type PICKAREA to pick areas, PASET for settings.")
(princ)
