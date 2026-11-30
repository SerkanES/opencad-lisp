;;; ===========================================================================
;;; PICKAREA.LSP  -  Area by clicking inside a closed region
;;; Requires the OpenCAD LISP plugin 1.1.2 or later (oc-highlight, getpoint keywords).
;;; ---------------------------------------------------------------------------
;;; Click inside any closed area - lines, arcs, circles, ellipses, polylines
;;; (with arc segments), rectangles, splines, or any mix of them that meet or
;;; cross. The boundary that is measured is highlighted, and its area and
;;; perimeter are shown on the command line. Islands are subtracted.
;;;
;;; Commands
;;;   PICKAREA  Prompt: Pick interior point or [Prefix/Suffix]
;;;             Type P / S to set the label prefix ("Area" -> "Area: 12.50") or
;;;             suffix ("m2" -> "12.50 m2"); "." clears it. Both are kept for
;;;             the drawing session. With neither set the label is the number.
;;;             1. Pick an interior point: the boundary is highlighted and the
;;;                area and perimeter are shown.
;;;             2. Pick where the area label goes - or press Enter (right-click)
;;;                to skip the label. Esc ends the command.
;;;             3. Pick the next interior point, ... Enter ends the command.
;;;   PASET     Settings: units, decimals, prefix, suffix, label on/off, height,
;;;             perimeter in the label, draw boundary polylines.
;;;
;;; Notes
;;;   * Objects on frozen or switched-off layers are not used as boundaries.
;;;   * Ends must really meet (no gap tolerance), as for a hatch with gap 0.
;;;   * Turn object snap off (F3) if a click near a line snaps onto it.
;;; ===========================================================================

;; Settings are global variables, so they stay for the whole drawing session.
(if (not *pa-scale*)    (setq *pa-scale*    1.0))   ; area multiplier, e.g. 0.000001 for mm2 -> m2
(if (not *pa-dec*)      (setq *pa-dec*      2))     ; decimal places
(if (not *pa-prefix*)   (setq *pa-prefix*   ""))    ; label prefix, e.g. "Area" -> "Area: 12.50"
(if (not *pa-suffix*)   (setq *pa-suffix*   ""))    ; label suffix, e.g. "m2"   -> "12.50 m2"
(if (not *pa-lsuffix*)  (setq *pa-lsuffix*  ""))    ; perimeter unit text, e.g. "m"
(if (not *pa-label*)    (setq *pa-label*    "Yes")) ; "Yes" = ask for a label position
(if (not *pa-labper*)   (setq *pa-labper*   "No"))  ; "Yes" = perimeter on a second label line
(if (not *pa-txth*)     (setq *pa-txth*     2.5))   ; label text height
(if (not *pa-keep*)     (setq *pa-keep*     "No"))  ; "Yes" = draw the boundary polylines

;; area in the chosen units; lengths use the matching length factor
(defun pa:area (a) (rtos (* a *pa-scale*) 2 *pa-dec*))
(defun pa:len (l) (rtos (* l (sqrt (abs *pa-scale*))) 2 *pa-dec*))

;; "<prefix>: <number> <suffix>" - each part only when it is set
(defun pa:area-text (a)
  (strcat (if (/= *pa-prefix* "") (strcat *pa-prefix* ": ") "")
          (pa:area a)
          (if (/= *pa-suffix* "") (strcat " " *pa-suffix*) "")))

(defun pa:len-text (l)
  (strcat (pa:len l) (if (/= *pa-lsuffix* "") (strcat " " *pa-lsuffix*) "")))

(defun c:PICKAREA ()
  (if oc-highlight
    (pa:run)
    (alert "PICKAREA needs the OpenCAD LISP plugin 1.1.2 or later."))
  (princ))

(defun pa:label (pos a p / txt)
  (setq txt (pa:area-text a))
  (if (= *pa-labper* "Yes")
    (setq txt (strcat txt "\\P" (pa:len-text p))))
  (entmake (list '(0 . "MTEXT") (cons 10 pos) (cons 40 *pa-txth*)
                 '(71 . 5) (cons 1 txt))))

;; ask for a text value; Enter keeps the current one, "." clears it
(defun pa:ask-text (msg cur / v)
  (setq v (getstring T (strcat msg " (. for none) <" cur ">: ")))
  (cond ((= v ".") "")
        ((and v (/= v "")) (vl-string-trim " :" v))
        (T cur)))

(defun pa:run (/ pt res lp)
  (princ (strcat "\nPICKAREA  Prefix: " (if (= *pa-prefix* "") "(none)" *pa-prefix*)
                 "   Suffix: " (if (= *pa-suffix* "") "(none)" *pa-suffix*)))
  (while (progn
           (initget "Prefix Suffix")
           (setq pt (getpoint "\nPick interior point or [Prefix/Suffix] <Enter to finish>: ")))
    (cond
      ((= pt "Prefix")
       (setq *pa-prefix* (pa:ask-text "\nLabel prefix, e.g. Area" *pa-prefix*)))
      ((= pt "Suffix")
       (setq *pa-suffix* (pa:ask-text "\nLabel suffix, e.g. m2" *pa-suffix*)))
      ;; an interior point: highlight the boundary that is measured
      ((setq res (oc-highlight pt))
       (princ (strcat "\n  " (pa:area-text (car res)) "   Perimeter: " (pa:len-text (cadr res))))
       (if (= *pa-keep* "Yes") (bpoly pt))
       (if (= *pa-label* "Yes")
         (progn
           (if (setq lp (getpoint "\nPick label position <Enter = no label>: "))
             (pa:label lp (car res) (cadr res)))
           (oc-highlight nil))))
      (T (princ "\n  No closed area found around that point."))))
  (redraw)
  (princ))

(defun pa:yesno (msg cur / k)
  (initget "Yes No")
  (setq k (getkword (strcat msg " [Yes/No] <" cur ">: ")))
  (if k k cur))

(defun c:PASET (/ v)
  (setq v (getreal (strcat "\nArea multiplier (1 = drawing units, 0.000001 = mm2 to m2) <"
                           (rtos *pa-scale* 2 8) ">: ")))
  (if v (setq *pa-scale* v))
  (setq v (getint (strcat "\nDecimal places <" (itoa *pa-dec*) ">: ")))
  (if v (setq *pa-dec* v))
  (setq *pa-prefix* (pa:ask-text "\nLabel prefix, e.g. Area" *pa-prefix*))
  (setq *pa-suffix* (pa:ask-text "\nLabel suffix, e.g. m2" *pa-suffix*))
  (setq *pa-lsuffix* (pa:ask-text "\nPerimeter unit text, e.g. m" *pa-lsuffix*))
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
